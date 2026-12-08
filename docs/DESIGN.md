# renderfi design

renderfi is a fast, GPU-first UI engine written in Rust with a stable, Vulkan-style C ABI.
It must be able to build anything from an Electron-style app to a Blender-class
editor, on Windows, macOS, Linux, iOS and Android, and be easy for both people and
AI to use.

This document is the reference for decisions. When code and this file disagree,
one of them is a bug.

## 1. Goals

- **Any UI.** Docking with animation, virtualized lists and trees, drop-downs,
  rich text with a cursor and selection, drag and drop, an SVG-style canvas,
  custom widgets, custom renderers, and embedded 3D views. A user must be able to
  build a scene graph editor, a timeline or Blender's whole UI.
- **Fast.** Under 1 ms of UI CPU time per frame for a full editor, 0% CPU when
  idle, and 100k-row lists that scroll at the display's refresh rate.
- **Stable ABI.** A C API in the Vulkan style (sType/pNext, create infos,
  handles, result codes, versioning). Bindings for any language are generated
  from one spec.
- **AI friendly.** CSS/HTML vocabulary, one obvious way to do each thing, strict
  errors, a machine-readable schema, and headless rendering plus a tree dump so
  an agent can check its own UI.
- **Minimal dependencies.** The core is std plus raw OS/GPU bindings.

## 2. Architecture

```
app / scripts / plugins
───────────────────────────────────────────────────────────────────────────
rf-app (optional)       window glue: renderer choice, input mapping, drag and drop
rf-app-kit (optional)   undo and redo · form validation (public API only)
  later: documents · keymaps · plugin host
───────────────────────────────────────────────────────────────────────────
renderfi        frame loop: styles → layout → text → display list → backend
  rf-core       node tree · reflection · values · threading · style resolution
  rf-layout     flexbox (grid later)
  rf-text       fonts · shaping · line breaking · hit testing
  rf-markup     HTML/CSS subset (milestone 2)
  rf-widgets    dock, tree, list, forms… built on the public API only
  rf-charts     <chart>: line/area/bar/scatter/pie/sparkline, M4 downsampling; TimeAxis
  rf-nodegraph  <node-graph>: nodes are real UI, the graph draws the wires (2.4.4.1)
  rf-markdown   <markdown>: CommonMark subset parser, block-diff rendering
  rf-syntax     regex engine, grammar files, incremental highlighter (code-editor, markdown)
  rf-math       <math>: MathML Core and a TeX subset, OpenType MATH layout
  rf-image      image file decoders (PNG, JPEG, ...), pluggable providers
───────────────────────────────────────────────────────────────────────────
rf-render       display list → backend
  fatmap        CPU (vendored C11, SIMD, multithreaded, deterministic)
  vulkan/metal/d3d12   GPU backends (later milestones)
───────────────────────────────────────────────────────────────────────────
rf-platform (optional)  windows, input, IME, per OS
rf-access (optional)    screen reader bridges (AT-SPI2 on Linux), on rf-dbus
rf-audio (optional)     devices, a real-time mixer graph, meters, decoders (docs/audio.md); uses no renderfi crate
rf-testkit (tests)      headless UI test driver: locators, input, waits, goldens
rf-inspect (tools)      the inspection and automation protocol: agent, socket server, client
rf-tool, rf-inspector   what tools in an app share; the inspector panel (rf-profiler is the other tool)
rf-capi         the C ABI (generated signatures, checked at compile time)
rf-gen          spec → C header, Rust FFI, reflection tables, JSON schema
rf-shadergen    GLSL UI shaders → HLSL, MSL, WGSL (our own small translator)
```

### 2.1 Retained engine, immediate-style API on top

- The core is a **retained tree**. Nodes keep style, layout cache, animation
  state and accessibility data. Animation, text selection, docking, idle
  frames and accessibility all need state that lives across frames.
- An **immediate-style builder** (`ui.build(parent, |b| ...)`) describes
  children in code each time data changes. It is compared with the existing
  children by key (or by position and type): reused nodes get only the
  properties that changed, so an identical build costs no relayout. This is how Blender
  works: the areas persist, and each panel's `draw()` rebuilds its contents.
- **Markup** (an HTML/CSS subset) compiles to the same tree. It is the
  recommended way to write app UI, because AI models know the vocabulary.
- Logic stays in the host language. The markup has no scripting.

### 2.2 Runtime reflection is the backbone

Every node type, its properties and the events it sends are described at
runtime. Built-in types come from the spec (`spec/renderfi.rfspec` →
`rf-core/src/builtin.rs`): `prop` lines give properties (kind, default,
flags, category, docs) and `event` lines give events (the action event
name, the handler property that holds the action name, and the payload
kind). From C: `rfGetTypeInfo`, `rfGetPropertyInfo`, `rfGetEventInfo`.
Native code or scripts register more with `register_type` (`rfRegisterType`,
with `RfEventDesc` for the names a native widget emits). A registered type
is indistinguishable from a built-in one. Commands (actions a node accepts,
like the accessibility actions) are not reflected yet.

The C ABI is **generic**: `rfSetProperty(node, atom, value)` rather than one
function per property. As a result:

- new widgets and properties are new reflection entries, not new functions,
  so the ABI barely changes between versions;
- the markup parser, the inspector, serialization, undo/redo, animation
  keyframing and the dev tools are all generic code over reflection;
- markup is the first "script binding": anything markup can do, every
  language can do;
- generated typed bindings call the generic API with constant atoms, so
  there are no lookups at run time.

Atoms (interned strings) are stable for built-in names (`builtin::atoms`).

### 2.3 Threading: one writer, any thread can submit

Creating and modifying widgets at runtime does not mean every widget is locked.

- **The owner thread** (the thread that created the context) mutates the tree
  directly.
- **Any other thread** calls the same API. Its changes are queued and applied,
  in order and one transaction at a time, at the next frame boundary
  (`apply_pending`, called from `update`). A node's handle is valid as soon as
  it is created, even when the creation is queued.
- **Transactions** group changes. In C, `rfBeginTransaction` and
  `rfCommitTransaction` group the calling thread's changes, so no frame ever
  shows a half-built panel.
- **Reads** run on the owner thread. Later, a snapshot of the last frame will
  be readable from other threads.
- **Resources** (fonts, images, paths) are immutable and reference counted, so
  any thread can share them.
- **The type registry** is copy-on-write. Only the owner thread registers
  types; after each registration it publishes a new snapshot that every
  thread reads (`Remote::registry`, `Remote::find_type`). So a worker can
  create nodes of any type registered so far (`rfCreateNode`, `rfFindType`
  and the other reflection functions see the same snapshot). Hot reload
  replaces a type at a frame boundary and keeps its id.
- **Inside a frame** the tree is read-only after the changes are applied, so
  the work could be shared out without locks. Today styles, text shaping,
  layout and paint recording run on the owner thread, one after the other.
  What runs in parallel: the CPU renderer (fatmap rasterizes on all cores,
  deterministically), image decoding and network loads (worker pools), the
  text layout of very long text fields (split over threads), and the scan of
  system fonts. GPU backends draw on the GPU.

Every C function has a thread annotation in the spec (`free`, `any` or
`owner`). A call on the wrong thread returns `RF_ERROR_WRONG_THREAD`, never
undefined behaviour.

### 2.4 Scripts and plugins

A scriptable editor is one use case, not the product. The core supports it with:

- **First-class runtime types.** Widgets, commands (operators), panels and
  property groups registered by scripts.
- **Scripts describe, the core executes.** Paint is recorded once into a
  display list and replayed until a reflected property changes. Animations run
  natively. Layout callbacks are cached by constraint. Scripts never run every
  frame.
- **Isolation.** Script errors become reported errors, never crashes. A watchdog
  catches runaway scripts. Hot reload keeps state. Optional capabilities limit
  what a plugin can access.
- **A script host interface.** Any runtime plugs into it, outside the
  core. The hosts are AngelScript (`examples/angelscript`) and QuickJS for
  JavaScript and TypeScript (`examples/quickjs`); each binding is an rf-gen
  emitter. TypeScript is run as Node and Deno run it: the types are erased
  (the subset of `tsc` with `erasableSyntaxOnly`), not checked. Both hosts
  share one live editor (`examples/scripting/live_editor.h`, `--live`): a
  component's script in a code editor beside it, applied as you type, with
  the errors at their lines. More hosts (Lua, Python, C#) are on hold.

### 2.4.1 Reactive state: signals (2026-11-29)

The design is [design/reactive-state.md](design/reactive-state.md); the guide
page is [guide/state.md](guide/state.md). In short:

- The state of a UI is in **signals**: values with a name (`scene.selected`,
  `todos`), stored in the `Ui`. A signal knows who reads it: properties,
  expressions, computed signals, repeats, watches.
- Markup reads signals in braces, in attributes and in text:
  `text={scene.selected}`, `<text>Hello {user.name}</text>`, `{count * 2}`,
  `class={["row", done && "done"]}`. The expression language is a strict
  subset of JavaScript with a small, fixed set of functions. It is parsed
  once into steps for a stack machine, and it has limits, so it is safe in
  documents that are not trusted.
- `Ui::set_data(path, value)` stores the value at once and puts the signal
  on a dirty list. The **flush** at the start of `update` goes to the
  readers of the written signals: each expression once, each property
  once. A frame with no write does one check. There is no virtual tree and
  no diffing: the tree is retained, and the set properties go through the
  incremental pipeline (2.5.1).
- A value that follows from other values is an expression or a **computed
  signal**. It finds what it reads by itself (no dependency lists), it is
  kept, and it is computed only when it is read and stale (no memo to write
  by hand).
- Markup writes signals with `{bind path}` (two-way) and with handlers of
  one assignment (`on-click={open = !open}`). `<show when>` builds a part
  while a condition is true. Components have props, `state=` and props of
  kind `bind`; the state of an instance is the signal `#<node>.<name>`.
- A **watch** runs code when a signal changed, once per frame, for work
  outside the UI. It is not for keeping state in step with other state:
  that is a derived value.
- Lists: `<repeat each={scene.objects}>` builds its children once per row
  of `Ui::set_list(path, rows)`. A field of a row is the signal
  `scene.objects.<key>.name`. Rows are keyed: new rows are built, removed
  rows destroyed, moved rows moved, and kept rows keep their nodes and
  state. List functions (`len`, `count`, `sum`, `min`, `max`, `any`, `all`)
  read the rows.
- Virtual lists (virtual_list.rs): `item-size="20"` (one height) or
  `virtual` (any height) on a repeat builds only the rows inside the
  nearest scroll container's view plus `overscan` lines, placed with
  `position: absolute` at their offset. The repeat is as long as all rows,
  so scrolling works. One building block, not a widget:
  - `Virtualizer` is the math without nodes: one length for all rows, or
    lengths of their own in a Fenwick tree (O(log n) lookups, O(n)
    splices). The data grid takes its row tops from it too.
  - After each layout `sync_virtual` measures the built rows (not with
    `item-size`), moves the window, and keeps the first row in view in
    place when rows above it change length or come and go (scroll
    anchoring, `overflow-anchor`). The anchor is taken before a splice
    from the placed rows (the keys are new already) and before measuring
    from the view; the scroll motion and a running `scroll_to_index` move
    with it. A limit of 12 passes per update stops loops.
  - List changes reach a virtual repeat as splices and moves
    (`ListChange`), so a splice in the middle of 100k rows touches the
    lengths only, and builds nothing out of view.
  - Rows are keyed and never get another key: a row that leaves the view
    is detached and kept (`keep-rows`, LRU) with its nodes and state.
    Recycling nodes by position (react-window) was rejected: bindings
    would change and state could show on the wrong row.
  - The focused row and its neighbours, the sticky header and the target
    of `scroll_to_index` are pinned (always built), so Tab reaches rows
    that were not built, and `scroll_to_index(.., focus)` focuses one.
  - Rows get `set-size` and `pos-in-set` (`aria-setsize`,
    `aria-posinset`) for screen readers.
  - `stick-to-end`, `sticky-field`, `lanes`/`lane-size`, `axis="x"`, and the
    actions `end-reached`, `start-reached` and `range` (queued in update).
  100k rows (virtual_bench): first frame about 50 ms (most of it
  `set_list`), a scroll step about 0.02 ms, a jump 0.3 ms, a splice in the
  middle 0.1 to 0.2 ms; 100k real rows with `content-visibility: auto`:
  630 ms, 8 ms, 71 ms and 58 ms.
  The tree view and the data grid keep their own slot pools (rf-widgets
  reuse.rs): their rows come from a model, not from a keyed list signal,
  and a slot shows whatever row is at its place.
- Other threads: `ui.signal_sender()` gives a `SignalSender` (`Clone +
  Send`). The writes of one call are applied together, in order, at the
  start of the next `update`, and the loop is woken.
- Every language uses the same signals through a few C functions
  (`rfWriteSignals`, `rfGetSignal`, `rfBindProperty`, `rfCreateWatch`), with
  sugar per binding (typed handles, descriptors, property wrappers).
- Tools show every signal with its value and its readers
  (`Ui::dump_signals`, the inspector, `Renderfi.getSignals`).

### 2.4.1.0.1 Media queries in code (2026-11-30)

`ui.match_media(q)` parses a query with the parser of `@media` and tests it
now (the web's `MediaQueryList.matches`). `ui.set_media_signal(name, q)`
keeps the signal `media.<name>` true while the query holds: markup reads it
like any signal, and a watch on it is the `change` event. The queries are
tested only when the viewport size or a setting (color scheme, contrast,
pointer, scale, mode) changed, so an idle app pays nothing. The C API has
`rfMatchMedia` and `rfSetMediaSignal`; the QuickJS host builds
`window.matchMedia` on them, AngelScript a `MediaQueryList` class.

### 2.4.1.0 Reacting to layout: observers (`renderfi/src/observe.rs`, 2026-11-29)

Web apps react to sizes and to what is in view with `ResizeObserver` and
`IntersectionObserver`, usually through hooks (`useInView`, `useMeasure`).
renderfi has both as one building block in the core, with the web's rules.

- **One function and an info struct.** `Ui::create_observer(&ObserverInfo)`
  with `ObserverKind::Resize` or `Intersection`; `observe`, `unobserve`,
  `disconnect_observer`, `destroy_observer`; entries from
  `take_observer_entries` (C: `rfNextObserverEntry`). An `owner` node ends
  an observer with its screen.
- **When.** `Ui::update` looks after the layout and the passes that can
  lay out again (content-visibility, virtual lists), before the frame is
  drawn. A handler in the frame (a handler in braces, `{bind path}`) can
  change the layout; the update then runs again in the same frame, and the
  web's loop rule holds: only nodes deeper than the shallowest node told
  about are told again, the rest come next frame with the web's warning.
- **No effects.** Markup gets the values as properties that renderfi
  writes (`in-view`, `content-width`, `content-height`), read with the
  two-way binding that fields use. So `useInView` is `in-view={bind
  path}`, not a hook with a dependency list. `on-resize` and
  `on-intersect` are actions. The properties are one row of atoms in the
  spec, so the scan of the changed nodes is one binary search each.
- **Cost.** No observer: one check per frame. Nothing moved (layout
  version, view key with the scroll offsets and the paint version, no
  animation): one compare. An intersection observer keeps its nodes by
  parent in groups of 64 children with the box around them (as
  `content-visibility` does in skip.rs), so a scroll frame of 10,000
  observed rows tests about 160 groups and measures the rows near the view
  and the ones that were in view. Below a transform the groups are not
  known and each node is measured.
- **Rejected:** a callback into app code during the update (the UI never
  calls the app; entries are data, like actions); a per-frame walk of the
  tree for markup observers (the changed nodes are enough).

### 2.4.1.1 The local data store (`rf-store`, 2026-11-28)

Apps ported from the web keep a local database that REST calls feed, and
the UI shows queries of it. `rf-store` is that database, as an optional
crate (the core does not know it).

- Records are immutable (`Arc<Record>`): a write makes a new record, so a
  reader always holds a whole one. A collection is a hash map by key plus
  its indexes (B-trees of (values, key)).
- A live query keeps its result in a chunked sorted list (chunks of at most
  512 records, with the start index of each chunk). A write costs one
  filter test and one sorted insert or remove per changed record, and
  gives each subscriber exact diffs (insert, remove, move, update, reset)
  in the rows of its window (offset and limit). No query runs again.
- One owner thread (the UI thread) reads and writes directly; other
  threads send whole transactions through a `Writer`, applied in order by
  `Store::apply` once per frame. A failed write undoes the whole
  transaction. Commits give change sets for undo and for observers.
- Views (`rf_store::view`) turn diffs into the smallest widget changes,
  through small hooks that cost nothing when unused:
  `Ui::splice_list`/`move_list_row` (a `<repeat>` changes only the rows
  named), `datagrid::refresh_rows` (no paint for rows out of view) and
  `Series::set_y` (O(log n) in the chart's min/max pyramid).
- Persistence runs on its own thread with group commit. The built-in
  backend is an append log of CRC framed transactions plus a snapshot,
  with generation numbers so a crash during compaction is safe; SQLite is
  opened with rf-syslib at run time; the web uses IndexedDB through the
  loader. No crates.io dependencies.

### 2.4.2 Built-in behaviour

- `input`: a one-line text field with caret, selection, typing,
  Backspace/Delete, word moves (Ctrl), Home/End, Shift to extend, mouse
  click and drag, scrolling to keep the caret visible, and `on-change` /
  `on-submit` actions. The app owns the clipboard (`selected_text`,
  `insert_text`). `password` shows a dot per character: the layout holds
  the dots and the editing core maps offsets between the text and the
  dots (in `layout_offset` / `text_offset`, where the IME composition is
  mapped too). A password is never given to `selected_text`, its
  accessible value is dots, word moves go to the ends, and input methods
  are off.
- `textarea` (a kind of `input`): a multi-line text field. Both share one
  editing core (`edit.rs`); an input is a field with one line.
  - Text: lines wrap to the width (`white-space: nowrap` or `pre` keeps
    each line on one line and scrolls sideways); line breaks are kept;
    pasted CR LF and CR become LF; tabs are kept. It does not grow with its
    text (default 10 em by 3 lines): size it with CSS. It scrolls
    (`overflow: scroll` by default, with the normal scrollbar and wheel),
    and the view follows the caret after a move or an edit, not after the
    wheel.
  - Keys: Enter makes a new line (Ctrl+Enter sends `on-submit`; in an
    input Enter submits). Up/Down move by visual line and keep the x.
    Home/End go to the visual line's ends, Ctrl+Home/End to the text's
    ends. End on a wrapped line goes to its end, and the caret remembers
    that it is there (upstream) and not at the start of the next line,
    which is the same offset; a click right of a wrapped line does the
    same, and Up/Down keep it.
    PageUp/PageDown move and scroll by a view. Ctrl+Left/Right and
    Ctrl+Backspace/Delete work by word (runs of letters, of punctuation,
    and spaces). Shift extends every move. Tab types a tab when
    `tab-inserts` is set (Shift+Tab, or Escape then Tab, still leaves);
    otherwise it moves the focus.
  - Mouse: a double click selects a word, a triple click a line, and a
    drag after them extends by words or lines. A drag selection outside
    the field scrolls it, faster the further out the pointer is
    (`is_animating` stays true meanwhile; the speed is
    `Ui::set_drag_scroll_speed`, 60 px/s plus 10 per pixel out). Clicks,
    drags and the IME area see the scrolling and transforms of all the
    containers around the field.
  - Undo: Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y. Typing at one place (and
    Backspace or Delete runs) merge into one step; a caret move, Enter or a
    paste starts a new one. A step stores only the replaced and inserted
    text, so a big text costs nothing extra; 500 steps per field. When the
    app sets the text itself, the history no longer fits and is dropped.
  - Painting: the selection is drawn per line, and a selected line break
    reaches to the right edge (like code editors). The IME composition sits
    at the caret on any line, underlined; `ime_area` follows it.
  - Accessibility: role `textbox` with `multiline` set.
  - Text: each field keeps its text in an `rf_text::TextBuffer`: the
    paragraphs (text between `\n`) in chunks of at most 128, with Fenwick
    trees over the chunks for counts, bytes and heights. The paragraph at
    an offset or a height is found in O(log n), and an edit rebuilds only
    the paragraphs it touches and reports them (`Change`). Character and
    word moves look at the paragraphs near the caret only. The `text`
    property follows: at once for an input or a text up to 64 KB, else
    only when asked (`Ui::get`, `Ui::sync_field_text`, the end of the
    edit), so typing never copies a big text. When the app sets `text`,
    the buffer takes over the difference (common start and end).
  - Speed: the layout is a `TextBlock` on the same chunked list: one
    `TextLayout` per paragraph. After an edit only the changed paragraphs
    are laid out and spliced in; the others are shared. A big edit keeps
    the layouts it removed, so its undo does not lay them out again. Only
    the lines in view are drawn. Many paragraphs to lay out (a new text, a
    new width) are shared out over threads. Ryzen, release, `--example
    notes -- --all` (ms):

    | lines (size)    | first layout | typing | caret down | wheel step | select all | replace all | undo of it | key + undo |
    |-----------------|------------:|-------:|-----------:|-----------:|-----------:|------------:|-----------:|-----------:|
    | 10,000 (0.5 MB) | 15  | 0.023 | 0.004 | 0.003 | 0.02 | 2.6 | 2.5 | 0.022 |
    | 100,000 (5 MB)  | 44  | 0.023 | 0.004 | 0.003 | 0.03 | 30  | 8   | 0.022 |
    | 1,000,000 (52 MB) | 456 | 0.023 | 0.004 | 0.004 | 0.02 | 395 | 74 | 0.022 |

    (Before the buffer, typing at 10,000 lines cost 0.2 ms and grew with
    the text.)
  - Rich text (the ground for a rich text editor): the buffer holds styled
    runs per paragraph (`rf_text::Attrs`: bold, italic, underline, colour,
    link). Edits keep and split them, typed text takes the style before it
    (or one chosen at the caret), and each run is a text piece in the
    layout (glyphs carry their colour; colour 0 still follows the node's
    colour). Links and underlines are drawn as lines. API:
    `Ui::field_toggle_style(node, FieldStyle::Bold)`, `field_set_color`,
    `field_set_link`, `field_style`, `field_rich_text`, `field_html`,
    `set_field_html`; `set_rich_text` turns on Ctrl+B/I/U and HTML paste.
    `copy_selection` gives text and HTML, `paste(text, html)` takes them
    (the app moves them to and from the clipboard as `text/plain` and
    `text/html`). Style changes are undo steps. A plain field has no runs
    and pays nothing.
  - Markup: the content of `<textarea>` is its text, kept as written (as
    in HTML: spaces and line breaks stay, one line break after the tag is
    dropped).
  - Right-to-left and mixed text: §5.4. Left and Right move the caret in
    text order; Home and End go to the ends of the line on screen.
  - Not yet: boxes inside text fields, paragraph styles (lists, headings)
    in rich text fields. (Paragraph styles are in `contenteditable`, below.)
- `contenteditable` (crates/renderfi/src/rich/, Cargo feature
  `contenteditable`): rich text edited in place, with real nodes.
  - The model is a list of blocks (paragraph, heading, quote, bullet and
    numbered list item with a depth, indent, alignment), each with an
    `rf_text::RichText` (bold, italic, underline, strike, code, link).
    Every edit is a splice of blocks; undo keeps the blocks before and
    after (runs of typing in one block merge into one step). Positions are
    (block, byte offset); the Selection API maps them to the text node of
    the block.
  - The view makes the nodes of the model: one text node per block (`p`,
    `h1`..`h6`, the text node in a `blockquote` or an `li`), spans for the
    runs, `ul`/`ol` for runs of list items. The host's children are kept
    as groups (one per block, one per list); a splice that keeps the
    shape of its blocks only refills their text nodes, else the groups
    around it are made again. So typing lays out one paragraph.
  - Why a model and not the nodes themselves: the web's own
    contenteditable is known for edits that make odd markup; the editors
    of the web (ProseMirror, Lexical, Slate) all keep a model and render
    it. renderfi does the same, and the nodes stay real markup for CSS.
  - The caret and the selection are drawn by the plain text selection
    (`FrameState::selected`) and a caret in one text node
    (`FrameState::rich_caret`); keys, the pointer, the input method and
    the clipboard go through the same doors as for text fields.
  - Each edit asks the beforeinput callback (a Rust closure, a C function)
    first: it is the only cancelable step, because actions reach the app
    after the input.
- `splitter`: drag to resize the node named in `resizes`, clamped by that
  node's `min-*` and `max-*`. This is the first piece of docking.
- Focus and keys: Tab and Shift+Tab move the focus through focusable nodes
  (inputs, nodes with `on-click` or `on-key`, or `focusable`;
  `focusable=false` opts a node out). `on-key`
  sends key actions from the focused node. `on-hover` sends enter and leave.
  `Ui::focus`, `start_edit`, `stop_edit` and `pointer` are for widgets and
  apps.
- Focus scopes and inert: `inert` (inherited) takes a subtree out of
  pointer input, focus, keys and the accessibility tree; the styling pass
  folds it into the same flag as `pointer-events: none`, so hit testing
  costs nothing more. `modal` makes a node a focus scope. The styling pass
  collects the `modal` nodes in tree order; after each update the last
  showing one is the active scope (`Ui::modal_scope`). Outside it,
  everything is inert, Tab goes round inside it, Escape and `on-dismiss`
  stay inside it. Scopes form a stack: each remembers the focus from before
  it opened (the focus at the end of the previous update, so a widget may
  already have moved it inside) and gives it back when it closes. Dialogs
  are built on this; popups opened from inside a scope go inside it.
- Type defaults count everywhere (cursor, transitions, roles, labels,
  handlers), so a widget type sets them once.
- Input never calls app code. It returns named actions (`on-click="save"`),
  the same in every language.
- Paint-only changes (hover colors, color transitions, theme colors) keep the
  layout: styles are recomputed, and layout runs only if a layout-relevant
  value changed.
- A changed property restyles only what it can reach. Most properties
  (`left`, `width`, `text`, a widget's `value`) give a new style to their
  node only. A value the children inherit (`color`, `font-size`,
  `pointer-events`) restyles the nodes below until one stops it. A change
  that selectors see (`class`, `id`, `checked`, `disabled`, a property
  that a stylesheet reads with `[attr]`, a new or removed child, a state
  such as `:hover`) restyles the nodes a rule can see it from (2.5.2). So
  moving or sizing a box with a thousand nodes inside costs one style,
  not a thousand (`FrameStats::styled` counts them, `FrameStats::matched`
  the ones whose selectors were matched again).
- Press, release and click actions carry the modifier keys, like key and
  drag actions. `Ui::modifiers` gives them for wheel events. Function keys
  are `Key::F(n)`.
- Drops from other apps: the app turns the window's drag events into
  `Input::DropEnter`, `DropMove`, `DropLeave` and `Drop`. The nearest node
  under the pointer whose `on-drop` takes one of the offered types
  (`drop-accept`: `files`, `text`, `uri`, `html`, `image` or MIME types)
  is the drop target: it gets `:drop-target` and `drop-enter`,
  `drop-leave` and `drop` actions (payload: file paths or text).
  `Ui::drop_accept` is the type to ask the window for. `Input::PointerCancel`
  ends a press and its drags when the system takes the pointer (an OS drag
  out of the window). No cost while no drag runs.
- Scroll physics (`renderfi/src/scroll.rs`, guide: scrolling.md). Every
  `overflow: scroll` node gets them; native widgets get each scroll as it
  comes (`Event::Wheel`).
  - Input: `Input::Scroll { dx, dy, source }` and `Input::ScrollPhase(..)`.
    The platform says what made a wheel event (`rf_platform::WheelSource`):
    macOS from `hasPreciseScrollingDeltas`, Wayland from `axis_source` and
    `axis_value120`, Windows guesses (whole 120 steps are a wheel), X11
    core buttons are a wheel (no XInput2 yet). Fingers down and up come as
    `Event::ScrollPhase`: macOS (with the system's momentum phases) and
    Wayland (`axis_source` finger, then `axis_stop`). An unknown source
    counts as a notch from 24 px. `Input::Wheel` stays: it moves at once.
  - Wheel notches glide to their target in 150 ms (ease out). A notch
    adds to the target of the running glide, and the new glide starts
    where the view is now at the speed it has (a cubic with that start
    slope), so a fast spin scrolls at an even speed with no jolt per
    notch. Every notch goes the same distance, as in browsers.
  - Touchpads move the view by exactly their deltas, on one container per
    gesture (the first that could move, latched at the first move). When
    the fingers leave, the speed of the last 100 ms starts a fling:
    exponential decay, `to - v * tau * e^(-t / tau)` with tau 0.35 s, so
    it travels `v * tau`. A touch stops it. With macOS momentum the system
    flings, renderfi follows its deltas.
  - Rubber band (`ScrollConfig::rubber_band`, on by default on macOS and iOS): past
    an edge a touchpad pulls with growing resistance, at most 40% of the
    view; letting go, a critically damped spring brings it back. A fling
    that hits an edge bounces on the same spring (its speed is capped so
    the band stretches no further than by hand). The offset itself is past
    the edge meanwhile (`Ui::scroll_offset` can be below 0); virtual lists
    and the scroll bar clamp it.
  - Fingers and pens (`Input::Pointer` with a kind and an id, touch.rs)
    are turned into the plain press, moves and release of one pointer
    before anything else sees them, with the device kept for the press
    (`press_kind`). So gestures, hooks, native widgets and rf-widgets keep
    one pointer model, and touch costs nothing per frame. The press then
    differs only where a phone's browser differs: every scroll container
    takes the drag (as `scroll-drag: mouse` does for the mouse) after a
    10 px slop, the focus moves on the tap, a long press is a right click,
    the hover ends with the lift, and two fingers either pinch a node that
    has `on-pinch` (the press is cancelled) or move the press by their
    middle. Rejected: a second input path for touch (it would double the
    press, drag and gesture code), and the browser's own touch scrolling
    on the web (the canvas is one element: the page cannot know what is a
    list).
  - Chaining: a container that cannot move further hands the scroll to
    the one around it, unless its `overscroll-behavior` is `contain` or
    `none` (`none` also has no rubber band). Notches chain by where running
    glides will end.
  - Snapping: `scroll-snap-type` (x, y, both; mandatory or proximity, 30%
    of the view), `scroll-snap-align` on items (start, center, end) and
    `scroll-padding`. A fling's end is moved to the nearest snap position
    (its speed changes, the curve stays). After a wheel burst (150 ms after
    the last event; the loop sleeps until then with `next_frame_in`), the
    view springs to the nearest snap position in the burst's direction.
    Snap positions are found by walking the container's built items, so a
    virtual list costs only its built rows.
  - From code: `Ui::scroll_to(node, ScrollOptions)`,
    `Ui::scroll_into_view(node, ScrollIntoView { block, inline, behavior })`
    (all containers around the node, nearest first), `scroll_target`.
    `scroll-behavior: smooth` makes them glide (150 to 350 ms by distance).
    C: `rfScrollTo`, `rfScrollIntoView`. Keys (arrows, Page Up/Down, Space,
    Home, End) glide the container around the focused node when no `on-key`
    handler is nearer; in a snapping container they go to the next snap
    position.
  - Reduced motion (`Ui::set_reduced_motion`, set by rf-app from
    `Platform::appearance()`): no glide, fling or bounce; jumps instead.
  - Cost: each motion is a closed-form curve of `Ui::now`, so the frame
    rate does not change the result and tests set the time. A scroll frame
    only writes offsets and makes a new display list: no style, no layout
    (tested: `FrameStats::styled == 0`, `relayout == false`). Hover follows
    when a motion ends, not on every frame. While nothing moves
    `is_animating` is false and the loop sleeps.

### 2.4.3 Accessibility

`Ui::accessibility_tree()` builds the semantic tree once, the same on every
OS:
- **Roles** come from `role`, or are inferred: `input` is a textbox
  (`textarea` too, marked `multiline`), a node
  with `on-click` is a button, `repeat` is a list, and text is text.
- **Names** come from `label` (or `label-key`). Without one, a node with a
  value (sliders, spin buttons, text fields) is named by the text just
  before it in a row, else by an input's placeholder; never by its own
  text, which is its value. Leaf-like roles (button, menuitem, tab,
  option, checkbox, switch, combobox, text...) are named by the text inside;
  containers (menubar, list, toolbar, group...) are not.
- **Leaf-like roles** (button, menuitem, tab, listitem, checkbox, option,
  switch, combobox, spinbutton) read as one item: the plain text inside is
  not listed again as children.
- **Each entry also has** the text field value, bounds, focus and disabled
  state, and the actions the node supports.
- **Descriptions**: `described-by` names a node (by id) whose text is
  read after the name, such as a form field's error message
  (`AccessNode::description`). `Ui::accessible_name(node)` gives one
  node's name without building the tree.
- **Trees**: the roles `tree` and `treeitem`, and the properties `level`
  (1 for top-level items), `expanded` (`none`, `true`, `false`) and
  `selected` on any node. The `tree-view` widget sets them on its rows.
- **More roles** for the second widget pack: `radio` and `radiogroup`
  (a radio reads as one item and is `checked` or not), `progressbar`
  (with `value-text`), `separator`, `link`, `navigation`, `region` and
  `searchbox` (a text field like `textbox`).
- **Relations** (`AccessNode::relations`): `labelled-by` (an id, or the
  label text just before a node with a value in a row), `described-by`
  and `controls` (ids). Bridges add the other direction (label for,
  description for, controlled by) and the members of a radio group.
- **Tables**: the roles `table`, `grid`, `treegrid`, `row`, `cell`,
  `gridcell`, `columnheader` and `rowheader`. `row-count` and `col-count`
  give all rows and columns of a long table that makes only the rows in
  view; `row-index` and `col-index` place a row or cell
  (`AccessNode::table`, `AccessBuilder::table` and `cell` for native
  widgets). Without them a bridge counts what it sees. A `tree` with
  `col-count` is a tree table. The data grid and the tree-view with
  columns set them.
- **Terminals**: the role `terminal` is one item whose `value-text` is the
  screen and whose `caret-offset` is the cursor (vterm sets them only
  while a screen reader listens).
- **Bounds** are where the node shows: the scroll of the nodes above it
  is taken off.

Plain layout boxes and unlabelled icons are left out.

Each OS bridge (AT-SPI, UIA, NSAccessibility, Android) only translates this
tree. `dump_accessibility()` gives tests and AI agents a semantic view of a
UI.

### 2.4.4 Screen reader bridges (`rf-access`)

- **Shape.** `rf_access::Bridge` is the same on every OS. Each OS is one
  backend module behind one `#[cfg]` with one function, `start`
  (`rf-access/src/backend/`): AT-SPI2 on Linux, UI Automation on
  Windows, NSAccessibility on macOS, and a DOM copy with ARIA roles on
  the web. AT-SPI runs on threads of its own; the other three answer on
  the UI thread and keep the windows in one `backend::local::Local`.
  What each of those three says for a node (roles, patterns, attributes,
  the events for a change, the request an action makes) is in a
  `*_map` module without OS code, so it is unit-tested on every OS.
- **The OS window.** UIA answers `WM_GETOBJECT` of the window, and
  NSAccessibility asks the content view. So the app gives the bridge
  each window's OS window (`Window::set_native`, an `rf_access::Native`);
  rf-app's `update_access` does it from rf-platform's `RawHandle`. It is
  sent while no screen reader runs too (one compare per turn), so the
  first question can be answered.
- **One bridge per app, a frame per window.** `Bridge::window(key)` names
  a window by the app's own key (rf-app: the platform window id); each
  window sends its own snapshots, title, focus and place, and gets its
  own requests. `Bridge::update` and the other short calls are the main
  window. rf-app's `AppWindow::update_access` does it for apps with
  several windows (the multiwindow example).
- **Snapshots and diffs.** While a screen reader listens, the UI thread
  builds a flat `Snapshot` of the tree after a drawn frame (one walk;
  the strings move and the text layouts are shared, nothing is copied)
  and moves it to the bridge thread. That thread compares it with the
  last one (`rf_access::diff`) and announces only the changes: children
  added and removed, names, descriptions, values, states, focus, text
  edits and caret moves. Queries are answered from the last snapshot, so
  the UI thread is never asked anything. The answers every OS needs are
  in the snapshot, not in a backend: `Snapshot::relations` (both
  directions, radio groups), `Snapshot::table` (rows, columns, headers,
  positions) and `TextGeometry` (character boxes from the glyphs, the
  lines as drawn, the character at a point).
- **Throttling.** Frames that come without input (an animation, a
  terminal's output) send at most `Options::snapshots_per_second`
  snapshots (10 by default). After input (`Ui::input_serial` changed, or
  a screen reader's request was applied) the next one goes at once. A
  held back snapshot is sent later: a small timer thread wakes the loop.
- **Requests.** What the screen reader asks for comes back as `Request`s
  (press, toggle, focus, set a field's text, set a value, move the caret
  or the selection, insert and delete text, copy, cut, paste);
  each is input to the UI (`Input::Access`, renderfi's `access_request`
  module; `rf_access::apply` gives it), so its actions come where a
  click's or a key's come (`AppWindow::access_actions` gives it to
  `WindowUi::input`). `Ui::activate` is a click without a pointer,
  `Ui::select_text` moves the caret. A new value is an action with the
  event `set-value` for the node's `on-key` handler (rf-widgets sets
  sliders and number fields and sends `on-change`). Copy, cut and paste
  select the text and run as edit commands of the UI, like the keys (the
  window's clipboard serves them); with the UI's clipboard keys off, the
  app gets an `rf_access::CLIPBOARD` action instead.
- **Coordinates.** On X11 the app tells the bridge where each window is
  (`Window::set_geometry` with rf-platform's `Window::screen_position`;
  `rf_app::update_access` does it), so screen coordinates are real, in
  device pixels. Wayland does not tell a window its place: there screen
  coordinates are the window's own logical pixels.
- **Opt-in and free.** The Linux backend reads `org.a11y.Status`
  (`IsEnabled`, `ScreenReaderEnabled`) and watches it; it connects to the
  accessibility bus only when one of them is on (or when forced with
  `Options::force` or `RF_ACCESSIBILITY=1`). Until then `Bridge::update` is
  one atomic load and no tree is built.
- **Threads.** One worker owns the state and writes to the buses; one
  reader thread per connection blocks on its socket. The worker waits on
  one queue that carries both bus messages and UI updates, so nothing
  polls. It wakes the UI thread (rf-platform `Waker`) for requests.
- **D-Bus.** `rf-dbus` is our own client, std only: the wire format, SASL
  EXTERNAL over unix sockets, calls, signals, match rules, and exported
  objects whose dispatch and introspection come from one interface
  description.
- **AT-SPI objects.** The application root (`Application`), a frame per
  window (`f<key>`), and one object per node (`w<key>n<node>`) with
  `Accessible`, `Component`, and where they fit `Action`, `Value`
  (writable), `Text`, `EditableText`, `Selection`, `Table` and
  `TableCell`. The relation set has labelled-by, label-for, described-by,
  description-for, controller-for, controlled-by and member-of. The parts
  a native widget describes (`AccessBuilder`) are objects too
  (`w<key>n<node>p<part>`); their actions go back to the widget
  (`Ui::access_action`). rf-app's `accessibility()` starts the bridge for
  apps (off on the headless backend); the modeler, vterm, the node graph,
  the multiwindow example and the guide app use it.
- **Live regions.** A node with the role `status` or `log` (polite) or
  `alert` (assertive) is a live region, as in ARIA: when it shows new
  text, or appears with text, `diff` gives `Change::Announce` with what
  it says (its name, else the text inside it, without buttons). rf-widgets
  toasts are `status` (`alert` for warnings and errors). AT-SPI sends an
  `Announcement` event and the `live` / `container-live` attributes, UIA
  `UiaRaiseNotificationEvent` (else `LiveRegionChanged`), macOS
  `NSAccessibilityAnnouncementRequestedNotification` with a priority, the
  web two hidden `aria-live` regions.
- **More requests.** `Request::Step` (increment and decrement: the arrow
  keys to the node, or a native part's own action), `Request::Expand`
  (a tree item gets an `expand` or `collapse` action for its `on-click`
  handler, which the tree-view takes; other nodes are clicked) and
  `Request::ScrollIntoView` (`Ui::scroll_into_view`).
- **Windows, UIA.** The bridge subclasses each window (`SetWindowSubclass`)
  and answers `WM_GETOBJECT` with `UiaReturnRawElementProvider`. The
  first request turns snapshots on. COM objects by hand (no crates): one
  element per item, made when UIA first asks, released when the item
  goes; a gone element answers `UIA_E_ELEMENTNOTAVAILABLE`. The window
  is the fragment root (its title comes from the HWND host provider).
  Patterns: Invoke, Toggle, Value, RangeValue, ExpandCollapse,
  SelectionItem, Selection, ScrollItem, Text and TextRange (characters,
  words, lines as drawn, `GetBoundingRectangles` from `TextGeometry`),
  Grid, GridItem, Table, TableItem. Relations are `LabeledBy`,
  `DescribedBy` and `ControllerFor`. `diff` becomes focus, property,
  structure, text and selection events, raised only while
  `UiaClientsAreListening`. Rectangles are screen pixels
  (`ClientToScreen`, `GetDpiForWindow`). With
  `ProviderOptions_UseComThreading` UIA calls the providers on the
  window's thread.
- **macOS, NSAccessibility.** A root element (`RfAccessElement`, a
  subclass of `NSAccessibilityElement` made at run time with rf-objc)
  hangs on the content view (`rf_objc::set_accessibility_root`, an
  associated object); `RfView` gives it as its child and sends it hit
  tests and focus questions. The first question turns snapshots on.
  One element per item, made when VoiceOver first asks, answering role,
  subrole, label, value, frame (screen points, y up), actions (press,
  increment, decrement, show menu, cancel), setters (focus, value,
  selected text range, disclosed), text by line and range (UTF-16
  offsets), table and outline rows. Changes become
  `NSAccessibilityPostNotification`. Public AppKit API only.
- **Web.** A layer over the canvas (`web/renderfi.js`) holds one element
  per item with its ARIA role and attributes, placed where the item is.
  It is off until the page turns it on: one visually hidden button "Turn
  on screen reader support" (or the loader option `accessibility: "on"`).
  After the first build only the changes go to the page (one JSON array
  per snapshot). The app's focus moves the DOM focus; keys on the layer
  go to the same handlers as the hidden text field, and text fields are
  real `<input>`s whose typing goes to the app. Clicks, focus moves and
  range changes from the screen reader become requests. A wasm build
  has no timer thread: the page's timer asks for a held-back snapshot.
- **Limits.** On Wayland screen coordinates are window coordinates (see
  above). A native widget's part cannot take a new value or text yet
  (its own actions work). Text attributes (fonts, colors) are not given.
  UIA: no Scroll pattern yet (ScrollItem works), no row headers. macOS:
  no "scroll to visible" action. The web: one window, and an app needs
  rf-app's `accessibility` feature in its wasm build. UIA, macOS and the
  web turn on at the first question and stay on. Linux tests run on a
  private `dbus-daemon` with the real registry and libatspi, never on the
  user's session bus; the UIA and macOS code is type-checked on Linux
  (their `*_map` modules are unit-tested); the web copy is tested with
  the showcase's wasm on a small fake DOM (`web/tests/access.mjs`). The
  list of checks with real screen readers is in
  `docs/screen-reader-tests.md`.

### 2.4.5 Desktop services (`rf-services`)

File dialogs, notifications, single instance, URL schemes and file types,
and opening URLs and files with the default app.

- **One async API.** A call starts the work and returns a `RequestId`;
  the answer is an `Event` in a queue (`Services::take_events`), and a
  wake callback runs (rf-app connects it to the platform `Waker`). The
  UI thread never waits: the Linux backend talks D-Bus on its own
  threads, Windows runs each dialog on a worker thread in a COM
  apartment, macOS uses completion blocks on the main thread.
- **Nothing runs until used.** `Services::new` makes a channel. The
  first call that needs the OS starts the backend.
- **Shape.** The public types are the same on every OS (`ParentWindow`
  has a variant per OS). Each OS is one module in
  `rf-services/src/backend/`, behind one `#[cfg]`, implementing one
  private trait (`Backend`: dialog, notify, close, open), plus the single
  instance transport and the install helper.
- **Linux.** xdg-desktop-portal over rf-dbus: `FileChooser` and
  `OpenURI` with the Request/Response pattern (a `handle_token` fixes the
  request object's path; one match rule, added before any call, covers
  all answers). `xdg-open` (no shell) when the portal is missing or
  refuses. Notifications through `org.freedesktop.Notifications`, or
  the portal's `Notification` in a Flatpak. The dialog parent is
  `Window::export_handle`: `x11:<id>`, or on Wayland `wayland:<handle>`
  from xdg-foreign (`zxdg_exporter_v2`; exported at the first call, then
  cached; a popup gives its toplevel's).
- **Windows.** `IFileOpenDialog`/`IFileSaveDialog` by hand-declared COM
  tables, `ShellExecuteW`, tray balloons (`Shell_NotifyIconW`). Real
  toasts are a TODO: they need an AppUserModelID with a Start menu
  shortcut and WinRT (`ToastNotificationManager`) by hand.
- **macOS.** `NSOpenPanel`/`NSSavePanel` as sheets,
  `UNUserNotificationCenter` (needs a bundle), `NSWorkspace`, through
  `rf-objc` (the one Objective-C helper of the repository; it also has the
  hand-made block ABI). Public APIs only;
  panels give sandboxed apps access to the chosen files. Security-scoped
  bookmarks (to keep that access after a restart) are documented, not
  wrapped yet.
- **Single instance.** Unix: a `flock`ed lock file and a socket in
  `$XDG_RUNTIME_DIR`; the lock makes it free of races and stale sockets
  harmless. Windows: a named mutex and a named pipe. A second launch
  sends its arguments and working folder and exits; the first gets
  `Event::Launch` (with the URLs and files found in the arguments). On
  macOS a bundle is single instance already: the platform layer's
  application delegate turns `application:openURLs:` and
  `applicationShouldHandleReopen:hasVisibleWindows:` into
  `rf_platform::AppEvent`s (`Platform::set_app_handler`; rf-platform does
  not know rf-services), and `rf_app::wake_services` passes them on with
  `Handle::send` as `Event::Launch(..)` and `Event::Reopen`. URLs that
  arrive while the app still launches are kept until the handler is set.
- **URL schemes and file types.** `register` is an explicit install
  helper: a `.desktop` file, `mimeapps.list` and a shared-mime-info
  package on Linux, keys under `HKCU\Software\Classes` on Windows, the
  bundle's `Info.plist` on macOS.
- **Autofill** (feature `autofill`, off by default). HTML `autocomplete`
  is read once, in `rf_util::autofill` (the parser and one table of all
  field names with their iOS content type and Android hint; no OS code,
  tested everywhere). iOS and Android fill fields in themselves, and
  need the whole form for a login: the core has one small primitive for
  it (`Ui::autofill_form`: the fields with a field name around the edited
  field, their boxes and texts, and whether a form that went away was
  sent; `Ui::autofill_input`; `Ui::finish_autofill`), the platform layer
  turns it into the system's fields (`rf_platform::autofill::Sync`, no OS
  code, tested everywhere: hidden `UITextField`s on iOS, virtual children
  of one view on Android), and rf-app joins the two. Nothing of it runs
  on the desktop;
  the desktop has `rf_services::autofill::Autofill`, a store of what was
  submitted, keyed by field name and group, never holding passwords,
  codes or card numbers. It writes its entries as one secret to a
  `SecretStore` (the system's, `credentials::SystemStore`, which encrypts
  them; `MemoryStore` in tests) and never touches a file itself.
  rf-widgets (feature `autofill`) shows the suggestions with its popup
  list and fills a form's group in one pick; the core only knows the
  `autofilled` property and `:autofill`. `Services::me_card` reads the
  macOS contact card (Contacts framework) for the same list.
- **Safety.** `open_url` only opens the schemes the app allows (`http`,
  `https`, `mailto`, `file` by default).
- **Secrets.** `SecretStore` (set, get, delete, list by service and
  account) is the one interface for secrets; the autofill store and the
  app's own code take a `&dyn SecretStore`, and tests give them a
  `MemoryStore`. The system's store (`credentials::SystemStore`) and the
  password picker are behind the feature `credentials`, so a Rust app
  without them does not grow. Each OS uses its own store, never a plain
  file: the Keychain, the Credential Manager, the Secret Service through
  libsecret loaded at run time (an error without it), and on Android a
  keystore key that seals files (Android has no store that apps can list
  and read back). Store calls are synchronous: they are short, and an
  async API would add a thread to every backend. The C library always has
  them: `RfFeatureFlags` has no bit left, and the code is small. The
  picker is async like the other services (`Event::Password`). Guide:
  `docs/guide/credentials.md`.
- **Secrets behind biometry** ("sign in with Face ID", gap 601). One
  call, `Services::biometric(&BiometricInfo { op, .. })` (C: `rfBiometric`
  with an `RfBiometricInfo`), for status, set, get and delete. It is async
  (`Event::Biometric`) because a get waits for the user: each request runs
  on a short worker thread, never on the UI thread. The store is a trait,
  `BiometricStore` with one `run(&info)`; `FakeBiometrics` scripts the
  prompt in tests, so no test touches a keychain. The item is the plain
  item of the same service and account (Apple: one generic password with
  an access control; Android: the plain delete removes the biometric file
  and key too), so a sign out with `SecretStore::delete` cannot leave a
  token behind. Android seals with the public half of a key pair, so a set
  needs no prompt, as on Apple systems. Windows Hello needs WinRT, which
  renderfi does not reach: Windows and Linux answer a biometry of `None`.
- **Tests** run on a private `dbus-daemon` with fake portal and
  notification services written in the test, single instance in a
  temporary runtime folder, registration into temporary XDG folders.
  Windows and macOS are type-checked.

### 2.4.4 Native widgets

Some widgets are too complex for boxes and CSS: a
spreadsheet with a million cells, a code editor, an oscilloscope. A **native
widget** is one node whose measuring, painting, input and accessibility are
native code (`renderfi::native`, guide: `docs/guide/native-widgets.md`).

- **Still a normal node.** The type is registered like any other
  (`Ui::register_native`, or `rfRegisterType` with an `RfNativeWidgetInfo`
  in `pNext`), so markup, CSS, typed properties, data bindings, layout,
  z-order, clipping, opacity, transforms, hit testing, focus, Tab order,
  tooltips and accessibility need no special code. The engine keeps one
  widget instance per node and drops it with the node.
- **Callbacks:** measure, paint, event, cursor, properties changed, access.
  Only paint is required. Coordinates are local to the content box.
- **Requests, not calls.** A callback gets a context (`WidgetCx`,
  `RfWidget`) to read from. What it asks for (repaint, layout, a frame,
  focus, a property change, an action) is applied when it returns. So a
  widget never sees or makes a half-changed tree, and the C API can refuse
  re-entrant calls (`RF_ERROR_BUSY`) instead of being undefined.
- **Actions out.** `cx.emit("graph.connect", payload)` is a normal action
  (event "emit", `Action::payload`): input still never calls app code.
- **Caching.** The paint output is a piece of display list kept per node. It
  is reused until the widget asks for a repaint or its size, scale, opacity,
  text style, CSS variables or properties change. The frame's list refers
  to it with one nested command (`Cmd::List`, see section 4): it is never
  copied, and a widget that only moved gets another offset. Measure results
  are kept per (known size, room). Trees without native widgets pay one
  branch per hook.
- **Painting is display-list commands** (`Painter`): the same on fatmap and
  on every GPU backend, with no per-primitive node overhead. Moves and
  scales are applied while recording; turned drawing uses the list's
  transform commands.
- **Threads.** Instances live on the owner thread; all callbacks run there.
  Other threads reach a widget through properties (`Remote`, `Transaction`,
  `DataSender`), which land at the frame boundary as "properties changed".
  Instances are `Send` because a `Ui` can move to another thread.
- **Children.** A native widget may have child nodes. By default the
  engine lays them out by the node's `display`, paints them over the
  widget's drawing and gives them their own input. A widget that says so
  (`places_children`, a `layout` callback in C) places them itself: for the
  normal layout it is then a leaf whose `measure` may ask the children for
  their sizes (`rf_layout::measure_node`), and after the layout pass it
  gives each child a rectangle in local coordinates. The engine lays out
  each child's subtree for that size (`rf_layout::compute_layout_sized`),
  parents first, so such widgets nest. Children that are not placed are
  hidden. Everything after layout (paint, hit testing, focus,
  accessibility, scrolling) sees ordinary node boxes. A size that depends
  on children is measured again in every layout pass.
  `Children::place_clipped` also cuts a child at a rectangle (a cell
  under a sticky header): the clip is kept in the child's `NodeLayout`
  from its own corner, so it moves with the child; paint pushes it, hit
  tests stop at it, and a child cut away whole (or not placed) is not in
  the accessibility tree. `AccessBuilder::embed(child)` puts a child's
  accessibility nodes inside one of the widget's own (a widget in a
  table cell). The wheel over a child goes to the native widget above it
  when no scroll container is between.
- **The rules of nodes are the engine's, also for a widget that paints
  itself.** Each native widget once had its own code for the focus, the
  edit keys, selection and copy, so a new rule of the engine (opt-in text
  selection, `user-select`) did not reach it: a formula was selected on
  any press. Now every event for a widget goes through one gate
  (`Ui::native_event`), and the engine does the rules there:
  a widget that is `disabled`, `inert` or outside the focus scope gets no
  input, no edit command, no paste and no focus (`NativeStats::inputs`
  counts what arrives, for tests); a press gives the focus to a Tab stop,
  with any button, and the widget is painted again when the focus moves;
  the edit keys of `EditKeys` come as `NativeWidget::command`, so no
  widget has a key table; `WidgetCx::focus_ring` draws the skin's ring
  only while `:focus-visible` holds; a widget whose node is a drop target
  is told where the drag is (`Event::DropOver`).
- **One selection model.** A widget says what it offers
  (`NativeWidget::selectable`): nothing, itself as a whole, a text, or a
  selection of its own. A `Whole` widget is one unit in the text selection
  of select.rs (a text node with one character) and a `Text` widget is a
  text node: the same `user-select` rules, the same press, drag, Select
  All and copy, and the engine paints the highlight behind the widget's
  cached drawing (no repaint of the widget). `copy` gives the content,
  with HTML next to the text. An `Own` widget (an editor, a grid) is like
  a text field: `user-select` does not apply, and its `copy` answers
  `Ui::copy_selection`, `Ui::selected_text`, the primary selection and a
  Copy that `command` did not use. Nothing is kept for this: the store is
  asked only when a selection changes or is painted.
- **A checklist, not a review.** `rf_testkit::check_native_widgets` runs
  every native type of a `Ui` through the rules (screen reader name, Tab,
  Tab out, focus ring, disabled, `user-select`, copy, cursor). Each crate
  with a native widget has the test, and a type without a case is checked
  as an empty element, so a new widget cannot skip it. It found widgets
  that took the focus and did not show it (the chart, the carousel, an
  empty grid) and widgets with no name (the 3D view, the profiler's
  views).
- **Input method.** A widget that edits text gives its caret area
  (`set_ime_area`, local). `Ui::ime_area` maps it to the window through
  scrolling and transforms, the opposite way of pointer events.
- **Text.** `TextLayout` wraps shaped text from the engine's cache: size,
  lines, caret for an offset, offset for a point, selection rectangles
  (the same code as text fields use).
- **C and C++.** The spec has `callback` blocks (function pointer types).
  The table of callbacks is a struct chained through `pNext`; the context,
  painter, children and access builder are handles valid during one
  callback. A text layout (`RfTextLayout`) belongs to the `RfWidget` that
  made it and ends with the callback too: no release call, nothing to
  leak, and a layout never outlives fonts or the cache; making it again is
  a cache lookup. The C++ wrapper makes a base class with virtual methods
  from the table and a class per handle.
- **Python.** The generated module has a helper (`rf.NativeWidget`,
  `rf.register_native_widget`, wrappers for the handles; the source is
  `crates/rf-gen/src/native_widget.py`). It keeps the ctypes callbacks and
  the instances alive and stops exceptions at the boundary.
  `examples/python/widget.py` is the tested example.

Measured (1600 x 1000, release, Ryzen + Radeon 8060S,
`cargo run --release -p rf-vulkan --example native_stress`):

| Case | Commands | Widget paint | Whole GPU frame |
|---|---|---|---|
| Sheet, 1000 x 1000 cells with text, scrolling | 2 000 | 0.1 ms | 0.35 ms |
| 100 000 rectangles, repainted every frame | 100 000 | 1.1 ms | 2.2 ms |
| Node graph, 2000 nodes, zoom 1, panning | 1 000 | 0.05 ms | 0.3 ms |
| Node graph, all 2000 nodes in view, panning | 15 700 | 0.4 ms | 0.85 ms |
| Idle | | none | none |

Before the nested command the cached drawing was copied into each frame's
list (about 9 ns per command): the same frames took 0.4, 4.1, 0.3 and
1.0 ms, and a frame that only reused 100 000 cached commands spent 0.9 ms
on the copy. Now that part takes no time.

### 2.4.4.1 The node graph (`rf-nodegraph`, 2026-11-29)

The first node graph was one native widget that painted everything from a
text format, so nothing could be inside a node. The new one, in its own
optional crate, turns this around: **the nodes are real UI, the graph
draws only the wires**. A `graph-node` is a box with any markup inside, a
`node-port` is a box that layout places, a `graph-edge` is a node that
names two ports and carries the look of its wire in its CSS.

Decisions:

- **One widget places the children through a view.** `node-graph` is a
  native widget that places its child nodes with `Children::place_with`
  and a `Viewport` (pan and zoom). A new view only moves the children
  (`WidgetCx::move_child`): no style, no layout, no paint of a node. At
  zoom 1 a child is only moved, so text stays sharp.
- **The wires are batches.** All wires of one look are one `Path` that is
  kept and drawn through the view's transform. A pan costs nothing for
  them. While nodes are dragged, only their wires are in a second batch
  that is made again each frame.
- **What cannot be seen costs nothing.** Nodes out of view get opacity 0
  (they are not walked for the display list and do not get the pointer).
  Below `detail-zoom` every node is hidden and the graph paints one box
  per node.
- **One node costs one node.** The graph keeps what it knows about each
  child and reads only the children that changed (`Children::changed`).
- **Ports are read after layout.** The place of a port comes from the
  layout of its node, which is final only after the layout pass. A hook
  (`UiHook::updated`) lets each graph that was laid out read its ports
  (`WidgetCx::rect_of`), make the lines and put the labels on them, before
  the frame's display list is made. So one `update` gives a full picture.
- **Edits are actions; the default is done by a hook.** A native widget
  cannot change the tree. The graph reports each edit (`graph.move`,
  `graph.connect`, `graph.delete`...), and the hook, which sees the
  actions of `Ui::input`, does the default: it adds the edge, removes the
  nodes, pastes copies, keeps the undo history. With `controlled` it does
  nothing and the app owns the model. The history names nodes by id and
  keeps removed nodes as data, so nothing lives outside the tree.
- **No special access.** Everything the graph needs is a public block of
  `renderfi::native` that other widgets can use: `Viewport`, `links`
  (line shapes, the distance of a point to a path), `rect_of`, `style_of`,
  `var_of`, `pointer_target`, `set_on`, `request_repaint_of`,
  `Children::changed`, `Painter::stroke_path`. The minimap is a second
  native widget that reads the graph from the tree and talks to it
  through properties.

Rejected: a transformed layer node between the graph and its nodes (one
transform for all children, but a second widget and a node the markup
does not show); a view transform inside the engine's paint and hit walks
(a new concept in the hottest code, for what placed children already do).


### 2.4.5 App kit: undo, forms, numbers and dates

Three things most apps need, kept small and general. Undo and forms are in
`rf-app-kit`, which uses only the public API (like rf-widgets), so apps
that do not use them do not pay. Number and date formatting is in the
engine (`renderfi::locale`), because `text-args` placeholders use it.

- **Undo** (`rf_app_kit::undo`): an `UndoStack` of `Command`s (apply,
  revert, a label). Commands with the same merge key that come within a
  time window (1 s) merge into one step; `seal()` ends a step (a drag
  ended). Transactions (`begin`/`commit`/`cancel`, nested) make one step
  of many. A `Limit` by steps and bytes drops the oldest steps. A clean
  marker gives "unsaved changes", also after undoing back to the saved
  state. The stack knows nothing about the UI: the context is a type
  family (`Context::Of<'a>`), so commands can change an owned document
  (`Owned<Doc>`) or a struct of borrows made per call (the modeler's
  `Parts { ui, widgets, timeline, scene }`), which Rust's borrow rules
  need when the parts live in different variables.
- **Undo for a UI** (`rf_app_kit::history`): widgets change their own
  value before they send "change", so `ValueTracker` keeps the last value
  of the watched widgets (read again only when `paint_version` moved) and
  makes `SetValue` commands. A widget bound to data records the data
  path (`Ui::binding_of`): the store has the old value, and undo sets it
  back for every bound property. `UndoMenu` disables Edit > Undo/Redo or
  shows "Undo Move Cube"; labels can be language keys, so the menu follows
  a language switch. The standard shortcuts are the menu items'
  (`Ctrl+Z`; `Ctrl+Shift+Z, Ctrl+Y`): a menu item can have several.
  While a text field is edited its own undo takes Ctrl+Z.
- **Forms** (`rf_app_kit::form`): rules are reflected properties
  (`required`, `min-length`, `max-length`, `pattern`, `min`, `max`,
  `validate`) on `input` (spec) and on select, combo-box, radio-group,
  date-picker (its `min`/`max` dates are rules too), time-picker,
  checkbox and number-field (rf-widgets). `Forms::frame` finds forms and
  fields again only when `Context::structure_version` moved (rf-core:
  bumped only by tree edits, nodes added, removed or moved, never by
  values), checks fields whose value changed, and sets the core `validity` property; CSS reads it as `:valid`, `:invalid` and
  `:user-invalid` (state bits, like `:checked`; a change restyles the
  subtree). `field-error` shows the first broken rule's message
  (`validation.*` keys with English built in) and is the field's
  `described-by`. `form:submit` validates, focuses the first wrong field,
  and sends the form's `on-submit` only when all is right. `pattern` is a
  regex subset compiled to a Pike VM: linear time for any pattern.
- **Locale** (`renderfi::locale`): `locale.*` keys of a language table
  (separators, currency and percent placement, date and time patterns,
  month and day names, first day of the week). `Locale` borrows the table
  (a few lookups, no allocation), and is made only for placeholders that
  have a format (`{n:number:2}`, `{d:date}`), so plain text pays nothing.
  `Date`/`DateTime` are the one copy of the Gregorian calendar math
  (Hinnant's day counts, ISO weeks); date pickers use it too. Month and
  day names have one set of keys: the date picker's calendar shows them
  through `{d:date:LLLL}` and `{d:date:EEE}` placeholders, and the time
  picker reads `locale.am`/`locale.pm`. They come from rf-intl's CLDR
  data for the language on show, under the app's table.
- Language layers: a library's words sit under the app's tables
  (`Ui::add_language_layer`). rf-widgets' layer is the files
  `crates/rf-widgets/lang/<tag>.lang` (in the binary, 34 locales), added by
  `rf_widgets::install`. The table the active language shows (CLDR names,
  then each layer from `en` to the most specific tag, then the app's
  table) is made when the language, a table, a layer or the format
  locale changes, never per frame; lookups stay one hash map. So an app
  adds a language with one file and writes no glue for the widgets.

Timings (release, Ryzen; `cargo run --release -p rf-app-kit --example
app_kit_bench`): a formatted placeholder text (`{n:number:2} on {d:date}`)
about 0.44 us with the locale made (0.16 us of it); an email `pattern`
0.6 us, and `(a+)+$` on 10,001 letters 0.34 ms (linear, no blow-up); an
undo push 0.17 us when it merges, 0.8 us as a new step, an undo 0.05 us;
`Forms::frame` 0.002 us when nothing changed, 1.7 us when one of 50
fields changed (it was 10.5 us while a text change, being a layout
change, made the form be scanned again).

### 2.5 Layout conventions

- Flexbox follows CSS Flexible Box Layout Level 1, with **border-box sizing
  everywhere**: `width`, `min-*`, `max-*` and `flex-basis` include padding and
  border, as if every stylesheet began with `* { box-sizing: border-box }`.
  Yoga and Taffy do the same. The HTML preset is the one exception: its
  sheet gives the HTML element types the browser's default (`content-box`,
  and `border-box` where Chromium's sheet has it), so a page without a
  reset has the boxes it has in a browser (2026-12-01). renderfi's own
  types, widget parts and native widgets stay border-box there too.
- The window root fills the viewport unless it is sized explicitly (like
  `html, body { height: 100% }`).
- `display: block` is HTML normal flow for block boxes: they stack, fill
  the width, and their margins collapse. `display: grid` is CSS Grid: track
  sizing with `fr`, `minmax`, `repeat` and `auto`, line and span placement,
  and auto-placement (dense too), named lines and areas,
  `auto-fill`/`auto-fit` and subgrids (Grid Level 2). Not yet: masonry.
- **Boxes in text** (HTML `inline-block`). Inline flow exists inside `text`
  nodes only. `span`, `b` and `code` children are rich text. Every other
  child (a box, an `svg`, an `image`, a widget) flows in the text like a
  word: `<text>Press <box class="kbd">Ctrl</box> to save <svg src="ok"/></text>`.
  - The child is laid out first, as a small layout of its own: as wide as
    its content, at most the text's width. rf-text then makes room for a
    box of that size (margins included) and says where it goes. So the
    child is a normal node with a normal rect: hit testing, hover, clicks,
    focus, painting and accessibility need no special code.
  - Line breaks: a box is like a letter. Lines break next to it only where
    the text there can break (a space, a hyphen), or when nothing else fits.
    A line grows to fit a tall box.
  - `vertical-align`: `baseline` (default) puts the first text line inside
    the box on the line's baseline; a box without text stands on the
    baseline. `middle`, `top` and `bottom` work as in CSS.
  - `display: inline-block` and `inline` lay out their children like
    `block`, `inline-flex` like `flex`. The `display` of a child does not
    decide whether it flows in text: its parent being a `text` node does.
    Outside a text node these values are plain `block` / `flex`.
  - A text node's own `text` comes before its boxes when it has no spans.
  - Not handled: boxes in text fields (`input`), and carets or selection
    around a box (boxes are for static text).
  - Cost: text without boxes pays nothing. A box is laid out when its
    text node is measured, got another size or holds a change (again
    only if it is wider than the text). The text cache key holds the box
    sizes, so a changed box gives a new text layout.
- Planned: per-side borders and border styles.
- **Direction** (`direction: rtl`, set by `dir="rtl"`): the layout style
  has one flag, `rtl`. A flex row then runs from right to left, the cross
  axis of a column and the columns of a grid start at the right, a block
  that does not fill its parent sits at the right, and an absolute box
  without `left` and `right` starts at the right edge. `left`, `right` and
  the four numbers of `margin` and `padding` stay physical. Every logical
  property (`margin-inline-start`, `padding-block-end`, `inset-block`,
  `inline-size`, `border-inline-start`, `border-start-end-radius`, ...)
  is kept aside while the style is computed (`Late::logical`) and put on
  its physical side in `finish`, when `direction` and `writing-mode` are
  known. A logical value and the physical value of its side are one
  group (CSS Logical 1, section 4): the later one in the cascade wins.
  The cascade gives the values by name; when a rule with a logical
  property matched, it puts the values of the box (margins, paddings,
  insets, borders, sizes) in the order of the cascade among themselves
  (`box_order` in rf-markup). `compute_layered` notes the place of each
  value (`Late::seq`): a physical value placed after a logical one keeps
  its side. The values set on the node have no order, so of them the
  logical one wins; a style attribute with a physical value after a
  logical one sends the values of the box through the cascade
  (`physical_after_logical`). The layout engine knows no logical sides.
  Content that overflows still scrolls from the left.
- **Writing modes** (`writing-mode: vertical-rl`, ...). The style keeps
  physical values. `Style::orient` (called at the end of `finish`, and
  again after an animation changes the layout style) makes, for a box
  that is vertical or has a vertical parent, a copy turned into the
  frame the layout works in: x runs along the lines, y across them, so
  width and height, the margins, paddings, borders and insets trade
  places, and flex rows, grid columns and `rtl` follow the text. A box
  whose axes are turned against its parent's (an orthogonal flow) gets
  two copies: the parent's frame sizes and places it, its own frame lays
  out its children; its inputs and its result are turned between them,
  and its lines wrap at the height of its containing block or the window
  (CSS Writing Modes 3, 7.3). `vertical-rl` puts its children at the
  other end of the frame's y axis when they are laid out (`Ctx::mirror`).
  The rects are turned back to the screen when the layout writes them, so
  painting, hit tests and the rest of renderfi see physical rects. Text
  in a vertical box is laid out as horizontal lines as long as the box is
  high, and drawn through a turn of 90 degrees (a transform in the
  display list); hit tests and selection turn the point back. Cost: a
  horizontal box in a horizontal parent has no copy (`oriented` is
  `None`), so the layout reads one more pointer per style and nothing
  else; a vertical box costs a turned copy of its style and the turns of
  its inputs and rects. Not done: upright CJK glyphs, a vertical caret
  in text fields, scrolling past the left edge of a `vertical-rl` scroll
  container, and `position: fixed` inside a vertical box.
- Not supported yet: `wrap-reverse`, baseline alignment, `order`, grid.
  `crates/rf-layout/src/lib.rs` (`compute_layout`) lists every deviation.

### 2.5.1 The update follows the change

`Ui::update` keeps every node's style, box and text between frames. A
frame only touches what changed, so the cost follows the size of the
change, not the size of the tree. The three passes:

1. **Styles.** rf-core lists the nodes that changed (`Tree::changed`,
   with their dirty bits) and the ones that left the tree
   (`Tree::detached`); nothing walks the whole tree. A changed node gets
   a new style, and so do the nodes the change can reach (see 2.4.2 and
   2.5.2). Two things keep one style cheap:
   - The style starts as the defaults of the node's type (made once per
     type) and only the values the stylesheets and the node declare are
     applied on top (`rf_core::style::compute_layered`).
   - The cascade's result is kept per node. A change that no selector can
     see (a `text`, a `color`, a `left`) reuses it: no selector matching,
     no value conversion. A new
     window size restyles everything only if it changes what an `@media`
     rule says (`StyleIndex::media_state`).
2. **Layout** (`rf_layout::compute_layout_cached`). rf-layout keeps, per
   node, the sizes it measured and the last layout, each with the exact
   constraints it was made for (`LayoutCache`). The frame reports the
   nodes whose layout style or content changed. Their results are dropped,
   and those of their parents, up to a **relayout boundary**:
   - a node whose size never came from its content (a set width and
     height; a stretched item in a container of fixed size): every answer
     it gave was fixed by its constraints and its own style, so nothing
     above it can change;
   - the parent of an absolutely positioned node, which the child never
     sizes (the playhead of a timeline, a terminal cursor).

   The boundary is laid out again with the constraints it had. Below a
   node that is laid out again, every child that kept its results and gets
   the same constraints is skipped with its whole subtree. Boxes are kept
   relative to the parent, so a subtree that only moves is not looked at.
   The cache keys are the exact bits of the constraints: a cached result
   is the same as a new one, and an incremental layout gives the very
   same numbers as a full one.

   **A change ends at the first node that keeps its size** (2026-11-29).
   Most boxes are no boundary of the kind above: a row of a list has the
   height of its label, and a list measures every row for its smallest
   size (the automatic minimum of a flex item). Before, a new text in one
   row of 1,000 laid out the list: 265 µs. Now the results of a node above
   a change are not dropped at once. The node is *checked*: every size it
   gave before is worked out again, for the very constraints it was asked
   with (the keys of its cache entries), and compared bit for bit. All the
   same: the node is laid out again where it is, and nothing above it is
   looked at. Else the node above it is checked in the same way. The
   deepest nodes are checked first, so each check reads the new sizes of
   what is below. A node whose own style changed is not checked (the node
   above reads its margins and its alignment): the check starts at its
   parent. A node that changed only in what is inside it (a text, a
   picture, its list of children) is checked itself
   (`LayoutCache::mark_content`; the frame knows the difference from
   `same_layout`).

   Why this is safe: the node above a node reads nothing of it but its
   style and the sizes it gives. The check does not apply where that is
   not so, and then the results are dropped as before:

   | Case | Why no check |
   |---|---|
   | The parent is a box with columns | It breaks the text of its children itself, between lines (`line_bottoms`): text of the same height can break elsewhere |
   | The node has `display: contents` (and children), or is `display: none` | Its children are laid out by the node above it; a hidden node has no sizes |
   | A size of the node comes from its content (`min-content`, `max-content`, `fit-content`, in `width`, `height` or a minimum or maximum) | The constraint in the key is then the size found, not the question that was asked |
   | The node was a leaf and has children now, or the other way round | A leaf is asked with simpler constraints, so its keys are not the questions a container gets. (A node whose content is skipped by `content-visibility` is asked as the container it is: `LayoutTree::left_out`.) |
   | The node was measured in more ways than its four slots hold | Not all its old sizes are at hand |
   | The node is the root | It is laid out from the window's size in any case |

   A baseline is a part of the sizes that are compared, and so are the
   margins that collapse through a block. So a row that lines its items up
   by baselines sees a new baseline, and block margins that changed reach
   the blocks above.

   The cost when the size does change is the same as before: the sizes
   the check works out are the ones the node above asks for next, and they
   are in the cache then. `LayoutCache::counters` counts the nodes laid
   out, measured, checked and the checks that ended a change;
   `FrameStats::laid_out` is the number of nodes laid out in an update.
   `RF_LAYOUT_CHECKS=0` turns the checks off (the layout is the same).

   **CSS `contain`.** `contain: size` gives the layout the size of the
   box without its content (`Style::CONTAIN_WIDTH`, `CONTAIN_HEIGHT`, with
   `contain-intrinsic-size` as the size the content counts as). `contain:
   layout` (`CONTAIN_LAYOUT`) keeps the margins of the children inside,
   gives the box no baseline and keeps what sticks out of it from the
   content size of the boxes above. With both, a box is a boundary of the
   first kind: nothing is checked. `contain: paint` clips at the padding
   box. `layout` and `paint` hold the `position: fixed` nodes inside and
   make a stacking context, as a transform does.

   **`content-visibility: auto`** (`renderfi/src/skip.rs`). What is inside
   a node out of view is not laid out and not drawn. The layout sees such
   a node as a leaf whose content has the size `contain-intrinsic-size`
   gives (with `auto`: the size it had when it last showed). The nodes
   inside keep their styles and have no boxes. After each update that laid
   something out, scrolled or moved the focus, the states are made right
   for the view (`FrameState::skip_pass`): a skipped node within 200
   pixels of the view shows, a node 320 pixels out of view is skipped, and
   the update runs again for them (at most 4 rounds). The nodes are looked
   at by parent, in groups of 64 children with the box around them and the
   number that show: a group with nothing showing that is far away costs
   one test. A node that shows or is skipped at the size it had ends the
   change at itself (the check above), so a scroll step costs the rows
   that come into view. A change inside a skipped node lays nothing out.
   The state depends on what was shown before, so a skipped node can have
   another size than in an update that starts over: this is the one place
   where the layout follows the history, as in a browser.
3. **Places and text.** Only nodes with a new box get their place in the
   window and their text layout made again. A subtree that only moved
   gets new positions (parent position plus local box, the same sum a
   full update makes), nothing else.

Some nodes lay out what is inside them on the side: a text node its
boxes (2.5), a native widget that places its children (2.4.4). The main
layout sees such a node as a leaf. A change inside goes up to that node;
only text nodes and widgets that changed, got another size or hold a
changed node are asked again. Their layouts use scratch caches that share
measured sizes during one update.

4. **The display list, from kept pieces.** The commands of a node and of
   everything below it are a list of their own (a piece) when they are
   enough to be worth it; the list around refers to it with one nested
   command (`Cmd::List` with offset zero, section 4). A piece is used again
   as long as nothing in its subtree changed and the values it got from
   above (opacity, offset, snapping) are the same. A new list then costs
   what changed plus the path from there to the root. Frames where nothing
   changed reuse the whole list.
   - What changes a node's commands: its style, box, text or image (the
     update marks the node); a scroll offset (compared with the offsets of
     the last list); a drawing or pixels replaced from outside (the nodes
     that show such things are remembered). The edited text field, the
     container whose scroll bar is hovered or held, and sticky nodes are
     recorded for every list. A change whose reach is not known
     (`invalidate_paint`: the scale, the text contrast) drops every piece.
   - A piece costs an allocation and a copy of its commands, so it must
     be used again to pay, and what changed for one list mostly changes
     for the next (a row being typed in, a playhead, a list that scrolls).
     So a subtree becomes a piece only when it is recorded a second time
     with nothing changed in it. A subtree that was recorded for another
     offset or opacity before is moving, with everything below it: nothing
     is looked up or noted there; the same holds below a scroll container
     whose offset changed. When every node is styled again or most of the
     tree changed, the list is built in one piece. So frames where
     everything changes cost what a list in one piece costs, and after a
     change the tree has its pieces back within two lists.
   - A node drawn out of tree order (z-index, fixed) is part of the piece
     of the node whose layer it is in.
   - The pieces are the very commands a list in one piece has, so the
     picture is the same bit for bit (`DisplayList::flatten`).
     `RF_PAINT_FLAT=1` builds every list in one piece.
   - **Runs of children** (2026-11-30). A row of a list is mostly too
     small for a piece of its own, so before, a change in one row recorded
     every row on the screen again (134 nodes in a list of 1,000 rows),
     and so did a change in a row out of view. Now the children of a node
     with 16 or more children are in runs of 4, and a run is a piece with
     the same rules. A change records the run of its row, and each other
     run in view is one command. A run is not dropped when something in it
     changes (that needs the place of the child among the children): it is
     checked when it is about to be used. `Kept::begin` notes per node the
     round of the last change in its subtree and the round of the last
     change of the node itself (its list of children too); a run holds
     while no child and not the parent have a later round than the run.
   - **A run that moved** (2026-11-30, on unless `RF_PAINT_MOVES=0`). A
     run whose children were all in view when it was recorded and are all
     in view now, and that only moved by a whole number of pixels (a list
     that scrolls), is used again with an offset (`Cmd::List::offset`).
     Not when something in it is drawn in a transform, a layer, a backdrop
     or at a fixed place (`Kept::unmovable`): their numbers do not follow
     an offset. A scroll step then records the rows that come into view and
     the runs at the edges, not every row. It is exact, bit for bit:
     - A glyph run has an origin (`Cmd::Glyphs::origin`), and each glyph's
       place is from there. The text of a node is placed from the whole
       pixels of its layout box less the scroll offsets; the glyph places
       hold only the part within the pixel and the place in the text
       (`textfield::TextAt`). A text that only moved keeps its glyph
       places bit for bit, and only its origin moves. Every backend adds
       the offset of a nested list to the origin first (the CPU renderer
       and the GPU builder shared by Vulkan, Direct3D 12, Metal and
       WebGPU), so the run at an offset has the places of a new recording.
     - A box snapped to the pixel grid is snapped first and moved after
       when the offset is on the grid (`frame::snap_off`), so its edges
       move with it.
     - The scale is a power of two (1, 2, 4) and the offsets are on the
       pixel grid (`Above::moved_to`): every number there is exact. At
       other scales (1.25, 1.5) a run that moved is recorded again.
     - "All in view" means the ink of every child is inside the clip, in
       the direction of the move: a child only partly in view may have
       parts left out of the list for the clip, and they would be missing
       at the new place (`kept::Whole`).
     `kept_tests::runs_moved_by_an_offset_are_exact` compares the list and
     the pixels with a new recording at scales 1 and 2.
     The run need not be of the children of the scroll container
     (2026-12-01). In a web page the rows are deeper: page, content,
     table, rows. Below a container that scrolled, no kept piece of a node
     holds, but the runs are still looked up, at any depth
     (`QUIET_SCROLL` in frame.rs).
   - **What is left out of a list** (2026-12-01). A node whose ink is
     outside the clip is not visited (`FrameState::ink_of`). A box with
     decorations has ink bounds too: its border box, made larger by its
     outer shadows and its outline (`frame::deco_reach`). Before, such a
     box had none, so a table whose rows have a border on one side
     recorded every row. Nodes with a transform, an effect or a border
     image still have no bounds.
   - What else a list costs is kept small: the walk's stack and the glyph
     lists of the last list are used again (a list that records the same
     text again allocates nothing), and the ink bounds note each child's
     place among its parent's children, so a changed row does not cost a
     search through 10,000 siblings. `FrameStats::painted` and
     `FrameStats::reused` count the nodes a list recorded and the pieces it
     used again. `RF_PAINT_RUNS=0` turns the runs off.
   - Code: `crates/renderfi/src/kept.rs`.

Checked by tests: `rf-layout` lays out random trees (flex, block with
collapsing margins, grid, columns, absolute boxes, hidden subtrees,
containment, nodes whose children are left out) after random edits both
ways and compares every number bit for bit (`tests/incremental.rs`; the
edits are reported as a change of the style or of the content, and the
test counts the checks that ended a change and the ones that did not).
Tests of their own show that a change ends at a row that keeps its
height, and that each case of the table above gets no check. `renderfi` does the same for whole UIs: random
changes (new, moved and destroyed nodes, classes, properties, text,
spans and boxes in text, text fields, native widgets with fixed and
content sizes and ones that place their children, hover, resizes across
a media query) go to two UIs, one updating incrementally and one starting
over before each update; styles, boxes, text and display lists must be
equal (`src/incremental_tests.rs`). The kept pieces have a test of their
own (`src/kept_tests.rs`): one UI gets random changes of every kind that
can change the picture (also scrolling, the caret and the selection,
compositions, transforms, transitions and animations, native widgets that
repaint, drawings and pixels replaced from outside, the scale, tool
overlays); after each step its list must be equal, command for command,
to a list made from nothing.

Measured (release, each number the best of four runs, before and after
this work; `style_bench`, the modeler timeline's `timeline` example, the vterm
`bench`, `tree_bench` and `notes`):

| Step | Before | After |
|---|---|---|
| Modeler (721 nodes): everything again (new fonts) | 1.58 ms | 1.23 ms |
| Modeler: window one pixel wider | 1.47 ms | 0.05 ms |
| Modeler: hover move, with display list | 0.032 ms | 0.012 ms |
| Modeler: click (press and release, two frames) | 0.28 ms | 0.10 ms |
| Timeline (1592 nodes): hover over keys, layout part | 0.18 ms | 0.006 ms |
| Timeline: scrub the playhead, layout part | 0.58 ms | 0.07 ms |
| Timeline: pan | 0.52 ms | 0.05 ms |
| Timeline: zoom | 0.53 ms | 0.14 ms |
| Timeline: drag a key | 0.51 ms | 0.007 ms |
| Terminal 200x60, all rows change, 50 colors per row (3201 nodes) | 3.04 ms | 1.39 ms |
| Terminal: full plain lines, all rows change | 0.45 ms | 0.33 ms |
| Terminal: typing, one row changes | 0.83 ms | 0.02 ms |
| Tree view, template rows (1350 nodes): wheel step | 0.89 ms | 0.24 ms |
| Tree view, template rows: click to select | 0.75 ms | 0.18 ms |
| Tree view: expand or collapse 90,000 rows | 0.57 ms | 0.46 ms |
| Textarea with 10,000 lines: typing | 0.20 ms | 0.20 ms |

Typing in the big textarea is the text field's own work (finding the
changed paragraphs), not layout. After this work the terminal's typing
frame spent most of its UI time in the display list; the kept pieces
(point 4 above) took that away. Measured the same way, a list in one
piece (`RF_PAINT_FLAT=1`) against kept pieces, medians of runs in turns
(the table above is older: the machine and the tree sizes differ a
little; `docs/perf-log.md` has every number and the steps that led here):

| Step | One piece | Kept pieces |
|---|---|---|
| Terminal (3201 nodes): typing, display list | 0.403 ms | 0.015 ms |
| Terminal: typing, all UI work of the frame | 0.457 ms | 0.071 ms |
| Timeline (1592 nodes): hover over keys, whole step | 55 µs | 14 µs |
| Timeline: drag a key, whole step | 129 µs | 64 µs |
| Timeline: scrub the playhead, whole step | 216 µs | 167 µs |
| Timeline: pan, whole step | 151 µs | 125 µs |
| Timeline: zoom, whole step | 233 µs | 202 µs |
| Modeler (826 nodes): hover move, with display list | 8.6 µs | 3.5 µs |
| Modeler: click (press and release, two frames) | 83.9 µs | 30.8 µs |
| Tree view, template rows (1350 nodes): click on a plain box | 73 µs | 26.5 µs |
| Tree view, template rows: click to select | 155 µs | 112 µs |
| Terminal: all rows change, 50 colors per row, display list | 0.453 ms | 0.462 ms |
| Tree view, template rows: fling frame | 71.1 µs | 68.9 µs |

The last two rows are frames where everything changes or moves: they
cost what they did. What is left in the timeline's scrub, pan and zoom
is layout (83, 35 and 108 µs) and the native widgets' own painting.

### 2.5.2 Restyling big trees, and memory per node

The style pass must scale to 50,000 nodes and 2,000 rules. Four parts do
that work.

**Invalidation sets** (`rf-markup/src/invalidation.rs`, as in Blink and
WebKit). When the rules are indexed, the index notes where each class,
id, attribute and state appears in the selectors. A change then restyles
only what a rule can see it from:

| Where the feature is | What a change restyles |
|---|---|
| In the subject (the last compound) | The node itself |
| Left of a space or `>` | The nodes below that can match: only those with the subject's id, class, tag or attribute (`Targets`), only as deep as the `>` reach |
| Left of `+` or `~` | The siblings after the node |
| Inside `:nth-child(... of S)` | Every sibling |
| Inside `:has()` | The nodes above (and before, with `+` or `~` inside) whose `:has()` compound fits. A bounded walk up the tree finds them |
| `:first-child`, `:last-child` (a child list changed) | At each child that became or stopped being first or last, what the rule reaches from it: the child for `.a:first-child`, the `.b` below it for `.a:first-child .b`. Each node keeps that bit from its last style |
| `:nth-child()`, the `-of-type` forms (a child list changed) | The same at each child whose number changed |
| `+`, `~` (a child came or went) | The children after it that the rule can match, and what the rule reaches below them. A `~` only when the child that came or went can be the element left of it |
| `:empty` (a child list changed) | The parent |

The rules that look at a child list are kept one by one, not as one set
for all sheets: each with the selector up to the compound with the place
(`.list > .row` of `.list > .row:first-child .b`: a child of another
parent keeps its style), or with the element left of the `+` or `~`
(`PlaceRule`, `SiblingRule`). A large app has such rules for every
screen. As one set, `.a + *` and `.x ~ .y .z` together would mean every
node below every later sibling, and a drawer that comes in next to the
page would style the page.

A rule for `::before` or `::after` is followed as any other rule. The
generated nodes of the elements it marks are matched again too.

Features inside `:is()`, `:where()` and `:not()` count for the compound
around them. Some rules are not followed closely: rules with `::part()`,
and nested selectors that the analysis does not follow. A change seen by
such a rule restyles the node, its subtree and the siblings after it. So
correctness never depends on the analysis being precise. A state change also checks the rest of the compound: for a node
that is not a `.btn`, `.btn:hover` restyles nothing. A state that no rule
can react to costs no update at all.

The tree tells the frame what changed. `Context::set` logs the old value
of every property that selectors read (`Tree::selector_changes`, dirty
bit `ATTRS`). A child list change marks the parent `CHILDREN` and the
moved child `SELECTORS`. The ancestors of the moved child changed, so it
and its subtree are matched again. The frame turns the class lists into
the classes that were added or taken away.

**The walk.** The marked nodes are styled parents first. A node whose
inherited values (text style, variables, cursor, pointer flags, `inert`)
stay the same stops the walk. Its children keep their styles, unless
they are marked themselves. Before, a class change restyled the whole
subtree.

**The ancestor filter** (`AncestorFilter`) is a counting bloom filter
(4 KB) of the tags, ids and classes above the node that is styled. Each
selector keeps up to four names that an ancestor must have. If one of
them is not above the node, the filter rejects the selector at once,
with no walk up the tree. Consecutive walks of siblings keep the ancestors
they share.

**Sharing.** Nodes of one type that match the same rules under the same
parent variables share one sheet (the converted values, `Arc<Sheet>`).
A sheet whose values read no variable, or read variables with the same
values, is shared under other parent variables too (the insides of
cards that each set a color of their own). A sheet with a value that
`inherit` read from a node above (`font: inherit` on a button) is
shared by the nodes that read the same values there, and one with a
value from `attr()` by the nodes with the same values for the
attributes it reads (the icons of a page, all with `width="24"`).
Nodes with the same type and sheet, the same inherited text and the
same style properties set on themselves share one `ComputedStyle`
(`NodeLayout::style` is an `Arc`; `ComputeCache` keeps the last 16 per
type and sheet). A restyle of a node with a style of its own changes
it in place.

**New nodes.** A node that no update has styled (a row that lands in a
list, with all in it) is matched whole. Nothing is asked about what its
own children changed: no rule saw them before. What the new nodes change
around them is the work of the first old node above them, as for any
child that came: it asks them which `:has()` arguments they fit (alike
nodes once), and the rules for places and siblings look at the children
next to the new ones. The stable rules of alike nodes are matched once
(`match_memo.rs`); the key of a node has, of an attribute that selectors
only compare with some values, what they can tell of it, so rows that
differ in a label are alike. The other rules (with `:has()`, a
sibling, `:nth-child()`) are asked for every node, but only those
that can match it: the part of such a selector without what looks at
siblings or children is as stable as a stable rule, and the memo
keeps which of these rules that part fits (the candidates). The
subjects of a `:has()` in an `:is()` with no name next to it are the
nodes that the compound around the `:is()` fits, not every node. A
text or a span that learns from its children whether it is a box is
styled again alone, from the rules it matched. The names in use on the page
(`NamesInUse`) and the lifted positioned boxes (`lift_positioned`)
follow the nodes that changed. The `::before` and `::after` nodes of
new nodes are made before the styles (`Ui::early_generated`). So a page
of new rows is one update, and it costs the new nodes: the counts of
`src/feed_landing_tests.rs` are the same after 12 rows and after 96.
(Also when the rows are watched with `on-intersect`: the observer
looks at the new rows and those near the view, and writes no
`in-view = false` to a node that never had it.)
`docs/perf-log.md`, sections 19 and 20, has the numbers.

Measured with `cargo run --release -p renderfi --example selector_bench`.
The tree has 51,026 nodes and 2,003 rules of every kind. Each cell gives
the style time and the number of nodes whose selectors were matched
again. "Before" is the engine without this work.

| Step | Before | After |
|---|---|---|
| First update (style part) | 626 ms | 50 ms |
| A class on a row (51 nodes) | 601 us, 51 matched | 34 us, 30 matched |
| A class on a panel (2,041 nodes) | 24.6 ms, 2,041 | 1.3 ms, 800 |
| A class on the root (all nodes), used by `.hot .label` and the like | 645 ms, 51,026 | 54 ms, 20,000 |
| A class that no rule uses, on the root | 580 ms, 51,026 | 1 us, 0 |
| An attribute on a row | 13.7 ms, 1,325 | 25 us, 11 |
| Hover over another cell | 837 us, 73 | 73 us, 6 |
| Focus another cell | 107 us, 10 | 7 us, 0 |
| Insert a row (51 nodes) in a panel | 31.2 ms, 3,086 | 0.26 ms, 51 |
| Remove a row | 30.8 ms, 3,035 | 12 us, 0 |

The first update is faster mostly because of the ancestor filter (most
descendant selectors fail at once) and the shared sheets.

**Memory per node**, counted by the allocator (`tests/memory.rs`, which
also holds the budgets):

| Node | Before | After |
|---|---|---|
| Plain box with a class | 1,516 bytes | 376 bytes |
| Text node | 1,540 bytes | 640 bytes |
| Checkbox (rf-widgets) | 1,364 bytes | 344 bytes |

Where the bytes went:

- The `ComputedStyle` (496 bytes) is shared by `Arc` (see above).
- The fields that few nodes use (image, icon, scroll bar look, rich text
  spans, boxes in text, a widget's clip) are one boxed `Option` in
  `NodeLayout`. A `NodeLayout` went from 728 to 112 bytes.
- The grid container properties are boxed in `rf_layout::Style`
  (`Style::grid`).
- The layout cache keeps the measured sizes of a node in a shared list,
  not in four slots per node. A slot went from 380 to 76 bytes. The
  constraints of the last layout are kept only in its key.
- A leaf with no content of its own (a plain box, see
  `LayoutTree::has_content`) is not measured through the cache at all.
  Its size is a few sums.
- Nodes with the same `class` share one string. The first property of a
  node takes the room of one property. The log of selector changes gives
  its memory back after each frame.

Not done on purpose: sharing the style groups one by one (text, paint,
grid). One `Arc` for the whole style costs one pointer read on the hot
paths. Nodes that match the same rules nearly always have the same whole
style.

**Node ids in blocks.** A thread that builds transactions takes node ids
from a block of 64 that it reserved (`Transaction::create`). So worker
loops do not lock the allocator for each node. The ids are the usual
generational handles: a handle of a destroyed node is stale, as before.
When the thread ends, the ids that it did not use are free again.

Checked by tests:

- `src/incremental_tests.rs`: random changes of classes, ids, attributes,
  `checked`, `disabled`, hover and focus, and new, moved and destroyed
  subtrees, under 160 random rules with every selector kind. The
  incremental styles, boxes and pictures must equal a full restyle, bit
  for bit.
- `src/invalidation_tests.rs` and `rf-markup/tests/invalidation.rs`: each
  kind of change, and the filter against matching without it.
- `tests/memory.rs`: the budgets.
- `tests/memory_pages.rs`: a page as a web app renders it with the HTML
  preset. Its bytes per node, how many styles, sheets and sets of
  variables its cards share, no allocation in a frame at rest, and no
  growth over 1,000 frames that replace rows. A node with declarations
  of its own that go through the cascade (a custom property in its
  `style` attribute) shares its sheet with the nodes that have the same
  declarations: the declarations are part of the key of the sheet cache.
  `docs/perf-log.md`, section 13, has the numbers.

The other benches did not get slower. These are medians of three runs,
the merged master without this work in brackets:

| Bench | With this work (master) |
|---|---|
| Modeler: hover, click, full restyle | 8.1 us (7.9), 71 us (73), 1.32 ms (1.31) |
| Timeline: zoom, pan | 218 us (267), 143 us (166) |
| Terminal with 3,201 nodes, all rows change | 3.10 ms (3.18) |
| Tree view with template rows: scroll step | 205 us (251) |
| Task grid: fling frame | 68 us (81) |

### 2.6 CSS: what we follow

We follow current CSS specifications and implement a documented subset,
without old quirks such as floats or table layout.

- **Now:** Flexbox; Custom Properties (`var()` with fallbacks, used for
  themes through `:root`); Media Queries (`min`/`max` width and height);
  selectors (type, `*`, `#id`, `.class`, `[attr]`, `[attr=v]`, `:hover`,
  `:active`, `:focus`, `:disabled`, `:checked`, `:first-child`,
  `:last-child`, `:root`, descendant and `>` combinators); `!important`;
  the normal cascade order; `calc()` with px, %, `+ - * /` and parentheses
  (kept as percent + px, so it costs nothing extra in layout; px, % and
  calc values animate into each other); negative margins and insets;
  `width`/`height` transitions to and from `auto` (as with CSS
  `interpolate-size: allow-keywords`, always on): `auto` at the start is
  the last laid-out size, `auto` at the end is measured with one extra
  layout when the transition starts (and again in a frame in which
  something inside the node got a new layout, so the slide follows its
  content), and the value goes back to `auto` when it ends. A transition
  that turns back is shorter, by the reversing shortening factor of CSS
  Transitions. The modeler's property sections slide open and shut this
  way.
- **Also now:** `transition` (§2.4.2); `@keyframes` + `animation` (count,
  `infinite`, `alternate`, `forwards`, delay, easing; run by the core, never
  by scripts); `display: block` and `display: grid`; `box-shadow`;
  `rgb()`/`rgba()`.
- **Also now:** motion between states (animate.rs, exit.rs,
  view_transition.rs).
  - `@starting-style` rules get an internal pseudo-class on their subject
    that matches only while the engine makes the starting style of one
    node (`ElEnv::starting`). A node appears when it has no style yet, or
    when it or a node above it was `display: none` (`NodeLayout::hidden`);
    its transitions then start from that style. Made only for a node with
    a transition that appears, in sheets that have such rules.
  - `transition-behavior: allow-discrete` on `display` and `overlay`
    (`top-layer`): the animator keeps the shown value (a hold) for the
    delay and the duration. A node that is held does not appear again.
  - Removed nodes: the web has no way to keep them, so renderfi adds
    `Ui::remove` and the state `:exiting`. With a rule that reacts to it,
    the node stays (inert) until no transition or animation moves in its
    subtree on the clock, then it is destroyed. A node that cannot be
    seen goes at once. Rejected: an `exit` class (it would collide with
    the app's classes) and a timeout prop (CSS says the time).
  - View transitions: the pictures are display lists of the subtrees;
    the old ones go into layers with a cache key, so a GPU draws each
    into a texture once. The parts are real nodes in the top layer, so
    the cascade and the animator style and move them with no new code;
    their rules (with keyframes per group) are a sheet put first in the
    cascade. Rejected: animating the parts in code (CSS could not change
    them) and a sheet per frame. The window (`root`) is drawn live under
    its old picture instead of in `::view-transition-new(root)`.
- **Also now:** boxes in text (`inline-block`, `vertical-align`; §2.5).
- **Also now:** `transform` and `transform-origin`:
  - Functions: `translate`, `translateX`, `translateY` (px or % of the
    node's own size), `rotate` (deg, rad, turn, grad), `scale`, `scaleX`,
    `scaleY`; up to four in a list, applied as in CSS. `matrix`, `skew` and
    3D functions give a warning and no transform.
  - It changes painting and hit testing, never layout. A press hits a node
    by its transformed shape; action coordinates stay screen coordinates.
  - It animates with `transition` and `@keyframes`. Lists with the same
    functions blend function by function, and `none` blends with any list.
    Lists with different functions switch at the end (CSS would blend the
    matrices). `transform-origin` animates too: its px and percent parts
    blend each on their own.
  - A transform that only moves is an offset, like scrolling: boxes still
    snap to the pixel grid. Inside a rotation or a scale nothing snaps.
  - Cost: a node without a transform pays one property lookup when it is
    styled, and nothing when it is painted (§4).
  - **Where a node is on screen.** `layout(node).rect` is the layout box:
    not scrolled, not transformed. `Ui::node_to_screen(node)` is the
    transform from those coordinates to the window (scroll offsets and
    transforms at and above the node, as the picture is drawn),
    `Ui::screen_to_node` the way back for a pointer position, and
    `Ui::screen_rect` the box on screen. Everything that follows a node
    uses them: the debug overlay, accessibility bounds, `Ui::activate`,
    popups and tooltips next to a node, rf-testkit, and widgets that follow
    the pointer (a slider in a popup that grows tracks the pointer).
  - **A transform changed from code** in frame after frame (a node that
    follows the pointer) has no transition to say that it animates. The
    frame counts such changes per node (`animate::CodeMoves`, a list that
    is nearly always empty): from the second change within 0.1 s the
    transform is marked as animating, so renderers reuse their sprites
    (§4). When the node rests, one more frame draws it sharp.
- **Also now:** code reads custom properties with `Ui::css_var(node,
  "--name")`, so palettes for canvas drawings or a terminal live in CSS.
- **Also now:** CSS Scroll Snap (`scroll-snap-type`, `scroll-snap-align`
  with one or two values, `scroll-padding`), `overscroll-behavior` (one
  value for both axes) and `scroll-behavior` (§2.4.2, scroll physics). Not
  handled: `scroll-margin`, `scroll-snap-stop`, the `-x`/`-y` longhands.
- **Also now:** `direction`, `unicode-bidi`, `text-align: start | end |
  left | right`, the `dir` attribute and the four `-inline-start` /
  `-inline-end` margins and paddings (§2.5, §5.4).
- **Planned:** CSS Nesting; per-side borders (the effects work).
- **Deviation:** border-box sizing by default (§2.5), except for the HTML
  elements of the HTML preset; `box-sizing: content-box` asks for the
  web's default.

#### 2.6.1 The web layer (2026-11-27)

The goal: a web developer writes the CSS and HTML they know and it works.
The user's decision on scope: "as close to HTML as we can, without old
legacy stuff like tables". So there is no table layout and there are no
floats; Grid and Flex do that work. The guide lists what is left
(css.md, "What is not supported") and has a porting page.

Rules for the whole layer: a feature costs nothing in a document that
does not use it, and every layout feature is in the random differential
tests (incremental equals a full update, bit for bit) of rf-layout and
renderfi.

- **Units and math.** `em`, `rem`, `vw`, `vh`, `vmin`, `vmax`, `ch`, `ex`
  (`ch` and `ex` are half an em), `calc()` over all of them, `min()`,
  `max()`, `clamp()`.
  - A length keeps its unit as a value (`LengthUnit`). It becomes px when
    the style is computed (`Length::resolve` with a `LenEnv`: the font
    size, the root font size, the window). Layout sees px and percent only.
  - The font size and the text color are applied first, so `em` and
    `currentColor` in the other values read them.
  - Math that needs more than "percent plus px" (`min(100%, 40rem)`) is an
    entry in a table for the whole program; the length holds its number,
    so `Length` and `Dimension` stay small and `Copy`
    (`LengthUnit::Expr`, `Dimension::Expr`). Layout works it out where it
    resolves the dimension. The CSS text table grows with the sheets only;
    the layout table (expressions with the font and window sizes put in)
    holds at most 4096 and drops the one used least recently. A number
    carries its slot's version, so an old number reads as `auto`, never
    as another expression.
  - The frame notes which kinds of units styles used. A window resize
    restyles every node only when a viewport unit is in use; without one
    it restyles the root, as before.
  - Number properties (`font-size`, `gap`, `border-width` ...) take
    lengths too; a percentage is a share for `opacity`, `font-size` and
    `line-height`. `line-height: 20px` is 20 px.
- **Colors.** All CSS names, `hsl()`, `hwb()`, `color-mix()` in `srgb`,
  `srgb-linear`, `oklab`, `oklch`, `hsl` and `hwb` (premultiplied, hue
  methods),
  `currentColor` (kept as a keyword until the style is computed).
- **Shorthands** are split into longhands when a sheet is parsed
  (`rf-markup/src/shorthand.rs`), so the cascade is right per longhand.
  - `margin`, `padding`, `gap`, `overflow`, `grid-row`, `grid-column`,
    `transition` and `animation` were properties before and stay
    properties (code sets them). The rule index splits them only when
    some sheet declares one of their longhands; a sheet without longhands
    pays nothing. A value the property cannot hold (`margin: 0 auto`) is
    split when the frame converts it.
  - The longhands of `transition` and `animation` share one place each in
    the one pass over the values that every node gets; only a node with
    one set puts the lists together again (`rf_markup::join_lists`, the
    CSS rule: the property or name list says how many, shorter lists
    repeat). The grid lines are applied after `grid-row` and
    `grid-column`, so they win for their side.
  - A shorthand with `var()` cannot be split early: each longhand holds
    the whole shorthand and is split after the substitution.
- **Selectors.** `+`, `~`, `:not()`, `:is()`, `:where()`, `:has()`,
  the `:nth-*` family, `:only-child`, `:empty`, attribute operators,
  `:focus-within`, `:focus-visible`, `:placeholder-shown`.
  - Some selectors make a change in one node matter outside its subtree:
    the later siblings for `+` and `~`, all siblings for `:nth-child(of
    S)`, the nodes above for `:has()`. The invalidation sets (2.5.2) know
    them, so the restyle reaches those nodes only where a rule needs it.
  - `:has()` is the costly one: write it on a narrow compound
    (`.card:has(...)`, not `*:has(...)`). A `:has(.x)` on a page with no
    `.x` costs no walk: the style pass knows which tags, ids, classes and
    attributes the tree has (`NamesInUse`). A rule that needs a name no
    node has is not tested at all on that page (the sheets of a large
    app have rules for every screen).
- **`::before` and `::after`** are real child nodes (`pseudo-before`,
  `pseudo-after`), made after the style pass for the nodes that were
  styled, and only when a sheet has such a rule. They get their style
  through the normal cascade (the rule matches the generated node under
  its host). Selectors do not count them. Creation order is by node id, so
  an incremental and a full update make the same nodes.
- **Stacking.** `z-index` makes layers inside a stacking context:
  negatives, then tree order, then 0 and sticky, then positives. Hit tests
  walk the same order backwards. With no z-index, fixed or sticky node the
  paint and hit walks are the plain tree walk they were. A positioned
  node without a `z-index` (absolute, or a declared `relative`) is drawn
  with the z 0 nodes, as CSS says, but without a stacking context of its
  own; it is lifted only when an in-flow sibling follows it
  (`lift_positioned`, worked out again when the tree's structure or the
  set of positioned nodes changes), so the absolute rows of a virtual list
  stay a plain tree walk. Differences from CSS: `z-index` works on every
  node, and later in-flow nodes further up the tree (not siblings) still
  draw over such a node.
- **`position: fixed`** is placed against the window's space and drawn
  from the window's corner, outside its ancestors' clips and scroll
  offsets; inside a widget that places its children too (rf-layout's
  `compute_layout_sized` takes the window's size for that). A transform
  above it is its containing block (CSS; also `perspective`, a `filter`,
  a `backdrop-filter`, `contain: layout` or `paint`, a `container-type`
  with a size and a `will-change` of these: `holds_fixed`): the style pass
  then makes it an absolute node. Which nodes are fixed is kept, so such a
  property that comes or goes styles the fixed nodes below once more in
  the same update.
  `scroll_into_view` takes sticky nodes where they stick and scrolls
  nothing above a fixed node.
  **`position: sticky`** stays in the flow and is shifted only when drawn,
  so scrolling lays out nothing.
- **The containing block on a web page** (`renderfi/src/containing.rs`,
  2026-12-01). rf-layout places an absolute box against its parent: in
  renderfi markup every box is a containing block. On a web page (the HTML
  preset) an HTML element without a `position` is not one. The style pass
  keeps the absolute nodes of such a page that have an inset; after the
  places of all boxes are known, one pass places each whose parent is not
  its containing block again against the nearest positioned ancestor (an
  axis without insets keeps rf-layout's static position; both insets and
  an `auto` size lay the box out again at the new size). Its local box is
  changed, as the anchor pass does. Cost: nothing without such nodes;
  with them, a walk up the tree per node and update that lays out. Only
  the nodes with a box laid out or moved on their way up to the block are
  placed again; a node that starts or stops being a containing block
  counts as moved. The style pass notes it (`cb_moved`) whatever changed
  its style, since `static` and `relative`, or a transform, change no
  layout style (gap 590: a `:has()` rule turned a drawer's frame
  `static`, and the drawer kept its old block until a resize).
- **Anchor positioning** (`renderfi/src/anchor_pos.rs`, 2026-11-30). The
  values (`anchor()`, `anchor-size()`, `position-area`, fallbacks) are
  kept beside the style (`rf_core::anchoring::AnchorStyle`); the layout
  style has `auto` there, so rf-layout knows nothing of anchors. After the
  layout and the places of all other boxes, one pass places the anchored
  nodes in tree order: it finds each anchor (the last acceptable node of
  the name), works out the containing block, the insets and the size of
  each place it can try, takes the first that fits, lays out the subtree
  at that size with the kept cache (nothing happens when the size is the
  same) and places it. Cost: nothing without anchored nodes (one test of
  an empty map); with them, the pass runs only in updates that lay
  something out, and costs a few tree walks per anchored node. Scrolling
  is like `sticky`: an anchored node is in the sticky set and is drawn
  moved by as much as the scroll offsets moved its default anchor since
  it was placed, with no layout. A node with fallbacks or `no-overflow`
  is placed with the scroll offsets of now, and is placed again in the
  next update when a scroll offset moves its anchors; the other nodes are
  placed as if nothing were scrolled, so their places do not depend on
  the scroll offsets (an incremental update gives a full one's boxes).
  Anchored nodes are lifted (drawn from their stacking context), so
  culling never skips one that a scroll moved into view.
  An anchored node adds nothing to its parent's content size
  (`rf_layout::Style::placed_later`, like a fixed node), so that size
  does not depend on where the pass puts it.
- **`visibility`**, `overflow: auto` (the same as `scroll`: bars show only
  when needed) and `clip` (the same as `hidden`). A box has one overflow
  mode: the stronger of `overflow-x` and `overflow-y`.
- **Flex and sizes.** `order` (layout order only; paint, hits and Tab stay
  in tree order), `align-items: baseline` (`LayoutTree::baseline`),
  `wrap-reverse`, `aspect-ratio`, `box-sizing`, and `min-content`,
  `max-content`, `fit-content` for `width`, `height`, `flex-basis` and the
  `min-`/`max-` sizes. A result that was asked with a baseline, or of a
  box sized by its content, never counts as a fixed relayout boundary.
  - A content size in `min_size` or `max_size` is measured where sizes are
    resolved (`Ctx::content_limits`, rf-layout): a measure of the node
    without its own size, cached like any other measure. While it is
    measured the bit `IGNORE_LIMITS` of `ignore_size` makes those bounds
    count as `auto`, which ends the recursion and keeps the cache keys
    apart. A style without such a bound pays four compares.
- **Columns.** `column-count`, `column-width`, `column-span: all`,
  `column-fill`, `column-rule`, `break-inside: avoid`. A break comes
  between two children or between two lines of a text leaf
  (`LayoutTree::line_bottoms`), two lines at least on each side. A broken
  leaf keeps one rect, its first piece; the others are
  `LayoutTree::set_fragments` (first line, offset, height). renderfi
  moves those lines in the text layout (`TextLayout::fragmented`), so
  painting, carets, selection and decorations need nothing new; hit tests
  pick the piece by x first (`TextLayout::line_at`) and a node's hit box
  takes its pieces. Boxes with children stay whole. The differential
  tests compare the pieces too.
- **Text.** `text-decoration` (drawn per line and per piece, from the
  font's own metrics), `text-overflow: ellipsis`, `text-transform`,
  `white-space: pre-wrap | pre-line | break-spaces`, `word-break`,
  `overflow-wrap`, `text-indent`, `vertical-align` (`sub`, `super`,
  lengths), `font-variant-numeric: tabular-nums` (the font's `tnum`
  single substitutions, kept apart from the other GSUB lookups and asked
  only for digits with the flag; a font without them gets each digit
  widened to the widest digit).
  Dotted and dashed lines are rectangles (round ones for dots) placed
  from the left of the text, so the pieces of a line join; a wavy line is
  a filled band (a path) made with the layout, so backends keep it
  rasterized by its id. Nothing of it runs for text without a decoration.
  `user-select` selects plain text with the mouse (select.rs): a
  selection is two points (text node, byte) in tree order and covers the
  text nodes between them; `auto` at the top means not selectable, so
  apps do not change. The selected range per node is a map the painter
  looks at only when it is not empty; the values are read from the node
  and the nodes above it at a press, so styling pays nothing.
  `TextStyle` is copied and compared for every node, so the rare values
  (indent, decoration color and thickness) sit in a shared table behind a
  `u16` (`TextStyle::rare()`).
- **Cascade.** `@layer` is part of the rule sort key, so it costs nothing
  when rules are matched. `@supports` is answered once, when the sheets
  are indexed. `inherit` copies the parent's computed value for the text
  properties and re-applies the parent's declared value for the rest;
  `initial` is the default of the base type `node`; `revert` is the node
  type's own default. `@property` gives a variable an initial value,
  `inherits` and a type (`syntax`).
  - rf-markup cannot read colors or lengths, so the engine gives it a
    check (`ParseOptions::values`, `StyleIndex::check_values`;
    `renderfi/src/custom.rs`). The parser uses it for `initial-value`;
    the cascade uses it for every value of a typed property, and a value
    that does not fit keeps the parent's (inherited or initial) value.
    Sheets without typed properties never call it.
  - A typed property moves in a transition of its own (or `all`) and in
    keyframes. The frame works out the moving values before the node's
    other values (`Animator::move_vars`) and runs the node's cascade
    again with them as the strongest declarations, so `var()` puts them
    in every property that uses them, at the node and below. Only nodes
    with a `transition` or `animation` on a page with typed properties
    do this; other pages pay one test of an empty list per styled node.
- **`@container`.** A style now depends on a layout result. The scheme:
  styles use the container sizes of the last layout; after layout, a
  container whose size changes what a query says marks the nodes inside,
  and style and layout run again in the same update, at most 8 rounds. A
  full update iterates the same way, so it reaches the same result. A
  container has size containment in layout (`Style::contain`): its size
  never depends on the styles inside it, which is what makes the loop end.
  A resize that crosses no threshold costs nothing extra.
- **The HTML preset** (`<link rel="preset" href="html">` or
  `Ui::use_html_preset`, `renderfi/src/html.rs`): the HTML element names
  as derived types with a user-agent sheet in its own `@layer`, so every
  app rule wins. Without the preset nothing is registered.
  - Inline content is sorted out when markup is loaded: text and inline
    elements written straight in a block become one `text` node; a block
    between them splits it. Nested spans are made flat.
  - `table` elements are on Grid: the table is one grid, row groups and
    rows are `display: contents-box`, and before each update the preset gives
    every cell its `grid-row` and `grid-column` by HTML's slot rules
    (`colspan`, `rowspan`). It looks at all tables only when the tree's
    structure changed, else at the tables of changed cells.
  - `display: contents` is rf-layout's: its children are visited in its
    place, and it gets the box around them. The style pass takes its own
    box away (no padding, border, margin, size, background, opacity,
    transform or effects; `style.rs` `no_box`) and hit tests pass through
    it, as CSS says. `contents-box` keeps the drawing of the box around
    the children, so a row's background and hover work.
  - With rf-widgets, `input` of type checkbox, radio and range and
    `select` are made as the widgets; without, they are errors.
  - List markers are real children (`li-marker`), made for any node with
    `display: list-item` (markers.rs): the styling pass lists the styled
    list items, and the markers are synced after the counters, for the
    list items only.
  - The sheet sets a browser's look (16 px, black on white); the app's
    rules win over it.

Three things keep the style pass cheap with all of this in it:

- **Shared cascade results.** Nodes of one type that match the same rules
  under the same variables get the same values. The frame finds the
  matching rules of a node (`StyleIndex::matching_into`), and looks the
  list up before it sorts declarations, replaces `var()` and converts
  values (`StyleIndex::cascade_matched`). A toolbar of buttons or the
  rows of a list do that work once. Nodes with their own variables then
  share one variable map, so their children share results too. A value
  read from a node above (`inherit` on a property that is re-read) is
  never shared. The table is emptied when the style index is made again.
- **Name lists are kept.** Selector matching needs the names of types
  and atoms by number. They were collected again for every update and
  every state change (about 3 us each, more than a hover costs); now
  they are made again only when a type or an atom is new.
- **One pass for the properties every node is asked for** (`transition`,
  `animation`, `cursor`, `inert`, `pointer-events`, `disabled`, `modal`):
  one walk over the sheet's values and the node's own, and the type's
  defaults kept per type.

Measured (release; `before` is the commit before the web layer, built as
a second binary; old and new binaries run in turns, best of 5 to 8
rounds each; the machine was loaded by other builds, so about 3% is
noise):

| Step | Before the web layer | After |
|---|---|---|
| Modeler: everything again | 1.338 ms | 1.319 ms |
| of which cascade and styles / flex / text | 1008 / 186 / 122 us | 975 / 191 / 131 us |
| Modeler: window one pixel wider | 47.6 us | 37.3 us |
| Modeler: hover move, with display list | 12.8 us | 7.8 us |
| Modeler: click | 104.8 us | 71.8 us |
| Timeline: hover over keys (whole step) | 63 us | 48 us |
| Timeline: scrub the playhead (layout / display list / step) | 77 / 57 / 197 us | 74 / 54 / 191 us |
| Timeline: pan | 53 / 62 / 165 us | 48 / 60 / 157 us |
| Timeline: zoom | 148 / 62 / 262 us | 142 / 60 / 258 us |
| Timeline: drag a key | 7 / 61 / 124 us | 3 / 60 / 120 us |
| Terminal, full lines: flex / text / display list | 333 / 21 / 75 us | 325 / 20 / 80 us |
| Terminal, typing: UI CPU | 365 us | 339 us |
| Tree view: wheel step | 63.9 us | 52.2 us |
| Tree view: click on a plain box | 21.7 us | 8.3 us |
| Tree view: click to select | 68.2 us | 40.3 us |
| Tree view: key down/up | 49.4 us | 41.8 us |

What is still slower than before the web layer:

- Flex and text inside a full restyle: about 3% and 7% (5 and 9 us of
  1.3 ms). The cause was not found; the style part more than pays for it.
- The terminal with 50 color runs per row (3201 nodes, every row new in
  every frame): in the bench, where a CPU render of the whole window
  runs between two frames, text is about 14% and the display list about
  20% slower (238 to 272 us, 341 to 414 us). In a long run of the same
  frames without the render in between they are 3.7% and 2% slower
  (187 to 194 us, 228 to 233 us). So the cost shows when the caches are
  cold: a node's layout record grew (the computed style from 536 to 584
  bytes, the whole record from 728 to 792). Making the record smaller
  is the open work.

### 2.7 The modeler's timeline (apps/modeler/crates/timeline)

A timeline editor in the style of After Effects and Final Cut Pro. It is
app code of the modeler, not a framework crate: a crate of the app on top
of renderfi and rf-widgets, with no access to the engine. It shows that
the public API is enough for an editor of this size. Its README.md tells
how to use it.

- **Model.** `Timeline` > `Track` (a layer, an audio clip, a video clip)
  > `Property` > `Keyframe`. It has no UI types. A key has a time, up to
  four values, an interpolation into and out of it (linear, bezier, easy
  ease, hold, auto bezier) and bezier handles. `Property::evaluate(time)`
  gives the values; every interpolation is a cubic bezier segment with
  handles that follow from its kind, so the curve drawn in the graph is
  exactly the curve evaluated. A handle has a time offset per value, so
  the x and y of a Position ease on their own. A key can be continuous
  (its two handles on one line) or broken. The model also gives the
  velocity (`Property::velocity`, `speed`) and the speed and influence of
  each key side (`ease`, `set_ease`), the numbers of After Effects'
  Keyframe Velocity dialog.
- **Two graphs.** The value graph shows a curve per value with bezier
  handles; the speed graph a curve per property (sampled every 3 pixels
  of the part in view) whose handles set speed (up and down) and
  influence (sideways). On a continuous, easy ease or auto bezier key the
  other handle follows; Alt breaks the tangent, as in After Effects.
- **Undo is values.** Every change is also sent once as an
  `Event::Edit`: the state before and after of the parts it touched (the
  keys of a property, a track's times and switches, the work area and
  markers). A drag is one edit, sent when it ends; Escape reverts it. The
  app keeps edits on its own stack (the modeler wraps them in an
  rf-app-kit `Command`), so the timeline needs no undo crate.
- **Dragging past the edge scrolls.** Drags in time keep the frame under
  the pointer when they began and follow the frame under the pointer
  now, so `frame` can pan the axis (faster the further out the pointer
  is) and send the same drag again.
- **View.** `TimelineView` builds the nodes for a model and edits the
  model on input. Like `Widgets` it has `input`, `handle` and `frame`,
  and it reports what happened as events (playhead, keys, selection...).
- **Time is percent.** Bars, clips and keys are placed in percent inside
  a few boxes that are as wide as the whole timeline at the current zoom
  (`tl-scaled`). Zoom and pan set `left` and `width` of these boxes and
  the range of the ruler; no key is touched and only those boxes get new
  styles.
- **State is paint.** Selected keys, rows and switches use `checked`
  (`:checked` in CSS); hover uses `:hover`. Neither needs a layout.
- **Dense things are canvases.** A waveform is one filled shape with a
  point per pixel column, read from a pyramid of sample peaks
  (`Audio::min_max`), drawn for the part in view and half a view on each
  side. The graph editor draws grid, curves and handle lines on one
  canvas; only keys and handles are nodes (to hover and drag). Film strips
  have image nodes only for the pictures in view. A new drawing is a
  repaint.
- **Colors of drawings come from CSS.** Code reads the computed `color`
  of small nodes (`tl-c-grid`, `tl-c-curve-0`, ...), so themes also reach
  what is drawn in code.
- **One layout per step.** After the view sets widget properties (a value
  field, the ruler's range) it calls `Widgets::sync` for that widget at
  once, so the next layout already shows the result.

- **The time axis has no UI.** `TimeAxis` holds the whole range and the
  part in view, and does the math: zoom at a pixel, pan, the scrollbar
  thumb, the box that stands for the whole range. It lives in rf-charts,
  so charts and the profiler's flame graph use it without the timeline.

Measured with 400 keys in 30 rows (1592 nodes, release), the update
without the display list (0.06 ms more): hover 0.006 ms (no layout), scrub
0.07 ms, pan 0.05 ms, zoom 0.14 ms, dragging a key 0.007 ms; a zoom step
with three waveforms on screen 0.08 ms plus 0.1 ms for the new drawings.
The update only visits what changed (2.5.1): the playhead is an absolute
box, so moving it lays out one node.

### 2.8 Three ways to make a widget

- **Markup and CSS**, with a node type for defaults (`add_type`): boxes
  and text; the app or CSS does the rest. No code runs for the widget.
- **A composite widget** (`rf_widgets::Composite`, registered with
  `Widgets::register_composite`): a control made of a few child nodes
  (parts) plus code. It has the life of the built-in widgets of
  rf-widgets: parts built once per node (a `parts-built` property on the
  node marks it, so the state is in the tree), `sync` after every change
  and from `Widgets::sync`, `widget:` actions and keys of the node, its
  parts and its popup, popups that take and give back the focus,
  tooltips, `on-change`, and a per-frame hook per type. One object serves
  all nodes of a type; a widget's state is its node's properties.
  rf-widgets' own widgets stay plain functions over one enum (they share
  popups, lists and name tables, and need no object per type); composite
  types are one more variant of that enum, so both go through the same
  dispatch. A UI without composite widgets pays one test per frame.
- **A native widget** (§2.4.4): one node that measures, paints and
  handles input itself, for content too large or too free for nodes.

A **markup component** (§2.8.1) is the first way made reusable: a node
type whose look is a template in markup. It can take the second or third
way's code too: `Widgets::attach_composite`, or `base=` a native type.

Guide: `docs/guide/widgets.md`, "Composite widgets".

### 2.8.1 Markup components (`renderfi/src/component.rs`)

There are two kinds. A `<component>` with no node of its own is the
default (`renderfi/src/open_component.rs`): a use is replaced by the nodes
of its template when the document is put together, with the props as the
caller's expressions. The tree is the tree of the markup written out, so
the page's CSS styles the inside, as for a React component. The design,
the decisions and what was built are in
[design/components-unscoped.md](design/components-unscoped.md). The rest of
this part is about the other kind, `<component scoped>`: a node type with
a style scope.

`<component name="card" scoped props="title count:int=0" actions="visit">` with
a template, used as `<card title="Mars">...</card>`. Guide:
`docs/guide/components.md`.

- **A real type.** Defining a component goes through `Context::add_type`
  (the path of `rfRegisterType`): props are reflected properties with
  kinds and defaults, actions are `on-<name>` properties and reflected
  events, other attributes of `<component>` (`role`, `focusable`,
  `class`...) are new defaults of the base type's properties. So CSS,
  reflection, the inspector, accessibility, rf-testkit and the C API need
  nothing new. `TypeInfo::component` marks the type.
- **A prototype, copied.** The template is built once with the normal
  markup builder (so every markup rule holds), then snapshotted into
  prepared nodes: type, converted and sorted properties, children, data
  bindings to replay. An instance is `Context::create_prepared` per node:
  no parsing, no coercion. 10,000 cards load in 15 ms against 44 ms for
  the same trees written out in markup.
- **Bindings.** `{prop}` in attributes and text is found when the
  component is defined; the attribute leaves the template and becomes a
  binding (node, property, pieces, a bit mask of the props it reads). An
  instance keeps the props' last values; a change sets only the bindings
  whose mask has a changed prop. `Ui::set` applies at once; every other
  path (data bindings, transactions, the C API) at the next `update`,
  which looks only at the changed nodes (`Tree::changed`).
- **Slots without slot nodes.** Light children (the page's nodes) are
  moved into the slot's parent at the slot's place; a slot is only an
  item in its parent's list of children in the prototype. So layout,
  inheritance and painting see the flat tree, as browsers do, with no
  `display: contents`. Fallbacks are made with the instance and kept
  aside while a slot is filled.
- **Scoped style is two numbers.** `Node::host` is the instance whose
  template made a node (null for the page and for slotted children). A
  `<style scoped>` sheet has `Stylesheet::scope` = the component's type
  id. In rf-markup, a rule of scope S matches only elements whose scope
  (`Element::scope`, the host's type id) is S; its ancestor walk skips
  other scopes and ends at the host, which only `:host` matches.
  `::part(name)` matches a node with `part` whose host the compound
  matches, from the host's scope. Rules are ordered by a layer above
  specificity: `:host` rules, then normal rules, then `::part` rules, so
  the outside wins as in shadow DOM. No selector is rewritten; the cost
  for a page without components is one compare per rule match.
- **Actions.** `on-click="@visit"` inside a template is renamed when it
  leaves `Ui::input`/`take_actions`: it becomes the instance's `on-visit`
  value with the instance as its node, through nested instances.
- **Sources.** Strings (`load_components`, `rfLoadComponents`), inline
  `<component>` in markup, files and bundles (`<link rel="component">`,
  `load_components_file`), included files, and URLs: a link's name gets a
  placeholder type at once; attributes it does not know are kept aside;
  when the file arrives the type is registered again (same id) and every
  node of it becomes an instance. Hot reload defines the file again and
  remakes each instance in place: same host node, same props, same light
  children.
- **Code.** A component can derive from a native type (`base=`; a script
  host registers that type with `rfRegisterType` and a callback table),
  or get a `Composite` with `Widgets::attach_composite`. A future
  script host needs no more than that: it defines components with
  `rfLoadComponents`, reacts to their actions and sets their props.
- **Skins.** A skin puts a component inside a widget's part: see §2.8.2.
- **Limits.** No `<repeat>` or `<include>` inside a template yet (they
  can be passed in a slot), no component deriving from a component, and
  `!important` is not turned round between scopes.
### 2.8.2 Skins (`rf-widgets/src/skin.rs`, `rf-widgets/skins/*.css`)

A skin is a stylesheet that gives every widget a whole look. Guide:
`docs/guide/skinning.md`; the table of all parts is in
`docs/guide/widgets.md` ("Styling each widget").

- **Nothing about the look is in Rust.** Widgets made of nodes keep only
  what they need to work as type defaults, which a stylesheet can change.
  Colors, shadows and sizes are rules or variables of the default look.
  What the code must know is read from CSS when something happens, not
  per frame: `--rf-tooltip-delay`, `--rf-tooltip-gap`, `--rf-popup-gap`,
  `--rf-dialog-close-time`, `--rf-toast-close-time` (`tree::var_number`), and
  the properties `row-height` and `indent` of a tree-view and `label-room`
  of a time-ruler through `Ui::cascaded` (node, then stylesheet, then type
  default; `Ui::get` does not see stylesheets).
- **Parts are a public interface.** Every part has a type name or a
  class, and answers to `widget::part(name)` too: the helpers that make
  parts (`tree::add`, `tree::adopt_parts`) set `part` and make the widget
  the node's host. A host that is not a component does not open a scope
  (`El::scope` in frame.rs), so the rules of the page still reach the
  part. This is the only change `::part` needed.
- **Icons are CSS.** The `icon` property of `svg` (a registered name,
  `url(file)`, or inline SVG in quotes) shows another picture in place of
  `src`. The frame keeps it per node next to the style and lays the node
  out again when it changes, so a state can change an icon.
- **`:focus-visible`** is a state bit: set with the focus unless a
  pointer press moved the focus to a node that takes no text. Focus
  rings use it.
- **Native widgets** (data grid, node graph, code editor) take the CSS
  font and color of their node, and variables for the rest
  (`--rf-grid-*`, `--rf-graph-*`, `--rf-code-*`: colors, metrics, icons). They
  parse the variables into a struct once per change:
  `WidgetCx::vars_changed` compares the node's variable map by pointer
  (the stamp keeps the map alive, so an address is never reused), and
  `skin::Kept` holds the struct. A paint does no style lookup.
  `Painter::svg` draws the icons a skin hands over.
- **Scroll bars** of scroll containers read `--rf-scrollbar-color`,
  `--rf-scrollbar-size` and `--rf-scrollbar-radius` when the node is styled.
- **A skin is three sheets**: `widgets` (the default look, unchanged),
  `widgets-code` (the code colors of rf-syntax for both sides),
  `widgets-skin`. Dark and light are the classes `dark` and `light`
  (variables on `:root, .dark` and `.light`), so a subtree can show the
  other side. Built in: `Harbor` (macOS-inspired), `Mono` (flat,
  monospace), `Slate` (Windows-11-inspired), and `Default`, which adds a
  look for `button`, `input` and the dock. `Widgets::use_platform_skin`
  picks by `cfg!(target_os)`; apps opt in. The skins use no OS assets.
- **Part templates.** A markup component named `<part type>-skin`
  (`slider-thumb-skin`) is made inside every new part of that type. The
  part itself stays: the widget's code finds it by type and it carries
  the handlers, so a template cannot break a widget. The other design,
  the component in place of the part, was not taken: the widgets compare
  part types in many places.
- **Checked by** `rf-widgets/tests/skins.rs`: every widget and popup in
  every skin and side without a warning, goldens of the gallery
  (`examples/skins`, `apps/skins`), a switch at run time, `::part`, a
  part template, a skin's metrics in tree, slider, data grid and tooltip.
- **Limits.** The paint model of the skins is the one CSS has when they
  were written (one border, one radius, a two-color gradient, one
  shadow). A template has no props. "Open" is a class, not a
  pseudo-class.

### 2.8.3 Template cells in the data grid (`rf-widgets/src/datagrid/cells.rs`)

A column of the data grid can show its cells as real nodes: a widget, a
markup component, or the markup of a `<grid-template>` child (guide:
data-grid.md, "Widgets and components in cells"). The grid keeps its
own paint for the other columns.

- **The model.** A `CellTemplate` names a node type and a prop list
  (`name:col(2) done:value index:row label:'x'`), or a fill callback. It
  lives on the `Column`, next to the column's kind: the kind is still the
  value that sorts, copies, pastes, and shows while a cell has no node.
  The app can set it on the grid (`set_column_template`, C:
  `rfDataGridSetColumnTemplate`), over what the source says.
- **One pool, shared.** `rf-widgets/src/reuse.rs` is the pool of the
  tree-view's template rows and of the grid's template cells: row `r`
  lives in slot `r % n` (an even `n`, enough for the view plus overscan),
  and a `Bound` keeps what each slot shows per prop and what the user
  changed. A slot that shows another row gets only the props that
  differ; for a component that restyles only the nodes bound to them.
- **Who does what.** A native widget cannot change the tree, so the work
  that needs the `Ui` (make nodes, set props, read changes) is
  `cells::sync`. It takes the pool out of the grid, works, and puts it
  back. It runs after input (`Widgets::input`), in `Widgets::frame`, and
  in the `datagrid::` functions that move the view, so props are set
  before the frame that shows them. The grid places the slots over their
  cells in its own `layout` with `Children::place_clipped`, at the rows
  they were given; so a slot always shows the row it is over, even
  before a sync. A scroll asks for a layout of the grid only: the slots
  are moved, the layout of everything else stays. A placed child that
  holds no changed node and gets the size it had keeps its layout and is
  only moved (frame.rs, `Local::dirty`): that halved the fling frame.
- **Writing back.** A prop the user changed (a checkbox's `checked`)
  goes to the column it is bound to through `GridSource::set_cell` and
  gives a `GridEvent::Change` with the `on-change` action; a prop bound to
  no column gives `GridEvent::CellEdit`. Actions from inside a cell are
  tagged with `GridEvent::CellAction` (row and column).
- **Keys and pointer.** Enter or F2 puts the keyboard into the active
  cell, Tab steps through its widgets and back to the grid one cell on,
  Escape goes back. A press on a part that takes no focus selects the
  cell. The controller code is `datagrid/interact.rs`.
- **Rows of their own heights.** `GridSource::row_height` (when
  `has_row_heights`) gives each row its height: the grid keeps the top of
  every shown row (8 bytes a row, made once per refresh) and finds rows
  with a binary search. Measured auto heights are not done: they need a
  node per row.

Measured (1200 x 800, release, Ryzen + Radeon 8060S, headless,
`cargo run --release -p rf-widgets --example task_grid`): 1,000,000
tasks, a checkbox column and a progress-bar component column, about 30
rows in view.

| Case | Time |
|---|---|
| a frame of a fling (wheel step + update + paint), 20 flings, 2,430 frames | 0.09 ms median, 0.17 ms at 95%, 0.33 ms worst |
| the same flings, both columns with the grid's own paint | 0.03 ms median |
| a jump to another part (every slot shows another row) | 0.41 ms |
| click a checkbox in a cell (input + frame) | 0.15 ms |
| nothing changed | 0.2 µs |
| cell nodes made | 80 before, during and after the flings: the pool stays at its size |

- **Limits.** Measured auto row heights are not done. The page's rules do
  not reach inside a component, so a component styles its widgets in its
  scoped style. Widgets in cells must not keep state of their own that
  is not a prop: a reused node shows another row. The C API sets
  templates but has no grid source yet.

### 2.9 UI tests (rf-testkit)

`rf-testkit` drives an app in tests like a user, in the spirit of
Playwright (guide: docs/guide/testing.md):

- A `TestApp` holds a `Ui` and the app's parts behind a small `Driver`
  trait (input, frame, handle, wake time), with a fixed size and a fake
  clock. `Widgets` and `Dock` are drivers; tuples combine them. A frame
  is update plus driver rounds until nothing changes, so tests are
  deterministic. Nothing touches the desktop, the mouse or the clipboard.
- Locators (`css`, `role` + name, `text`, `id`) are descriptions,
  resolved at each use. CSS matching is the frame's own (`Ui::select`),
  roles and names come from the accessibility tree.
- Actions aim at the visible centre of the element and fail when a user
  could not do the same (hidden, disabled, covered); scrolled-away
  elements are scrolled into view. `opacity: 0` counts as visible, as in
  browser tools, so fading popups can be used.
- `wait_for` and `settle` move the fake clock; image decoding gets real
  time while the clock waits.
- Checks read state through public queries (`Ui::computed`,
  `Ui::text_content`, the accessibility tree), and failure messages show
  the tree around the element.
- Goldens: text dumps, pixel hashes and PNGs with a tolerance and a diff
  image; `RF_BLESS=1` stores new ones. The modeler golden tests use them.
- A `Recorder` writes a live app's input as a script for `replay`
  (`RF_RECORD=file` in the modeler).

### 2.10 The code editor (`rf_widgets::code`, `rf-syntax`)

`code-editor` is a native widget in rf-widgets. It is not a built-in text
field. A code editor needs many carets, its own rows (for folding), a
gutter and popups. The text field has one caret and lays out every
paragraph. The editor uses the public API only. Guide:
`docs/guide/code-editor.md`.

- **Text.** The text is an `rf_text::TextBuffer`. Every change goes
  through one function (`Doc::replace_many`). It replaces the ranges from
  the last to the first. After each range, the anchored data moves with
  the text: line states, folds, diagnostics, markers, semantic tokens,
  inlay hints and find matches. Only the changed lines are searched
  again. The edits of all carets are one undo step. Typing runs merge.
- **Highlighting** (`rf-syntax`, no dependencies). A grammar is a data
  file. It has states with regex rules, word lists and trailing context.
  The longest match wins. One NFA per state holds all its rules. A lazy
  DFA runs it with one table lookup per ASCII byte.
- **Line states.** The tokenizer keeps the state stack at each line end.
  Each stack is interned to a `u32` and kept in a gap vector. After an
  edit, the changed lines are tokenized again. The lines after them are
  tokenized until one ends in its old state. From there, the stored states
  are correct. A sorted list of edited lines handles edits far apart.
- **Big files.** On open, only the lines in view are tokenized (at most
  20,000 before a paint). Idle frames do the rest, 4 ms each. A line past
  that point uses the stored state of the line before as a guess. The
  same grammars color Markdown code blocks.
- **Regex** (`rf_syntax::regex`). A parser makes a Thompson NFA. A lazy
  DFA finds the lines with a match. A Pike VM finds the leftmost match
  and its groups. The DFA keeps at most 4096 states, then starts again.
  Nothing backtracks, so a search is linear in the text.
- **Rows.** Each row is one line. Folded lines take no row. The folds
  become merged hidden runs with prefix counts. Row to line, and back, is
  a binary search. All rows have the same height. The view lays out and
  draws only the rows in view, with one glyph run per color
  (`Painter::draw_text_runs`).
- **Minimap.** The minimap is made of tiles of 64 rows. Each tile is a
  small image (`Painter::draw_image`). `Image::next` keeps the image id,
  so backends upload only the changed tiles. An edit draws its rows
  again. When lines come or go, the tiles after the edit are drawn again.
- **Editor services.** The editor asks with events: completion, hover,
  signature help and definition. The app answers through the API. A
  language server client (`rf-lsp`, section 2.11) needs no editor changes. Change events have byte
  offsets, line and byte column, and UTF-16 columns (for LSP).
- **New engine hooks.** `Painter::draw_text_runs` and
  `Painter::draw_image` are new. When no field is edited, pasted text
  goes to a focused native widget (`Ui::insert_text`). rf-app sends typed
  text to a focused native widget and turns on the input method for it.
  `Ui::load_file` loads a document on a thread, so it never blocks.

Measured on a Ryzen in release mode with the minimap on (`cargo run
--release -p rf-widgets --example code_bench -- --all`). Each step is the
input and one frame: styles, layout, the paint and the display list.

| lines (size) | open + first frame | background tokenizing | typing | Enter | caret down | wheel step | Ctrl+D (next match) | typing at 200 carets | find a regex |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 10,000 (0.2 MB) | 0.8 ms | 7 ms | 0.075 ms | 0.15 ms | 0.07 ms | 0.07 ms | 0.09 ms | 0.92 ms | 1.6 ms |
| 100,000 (2.2 MB) | 3.1 ms | 74 ms (16 idle frames) | 0.070 ms | 0.14 ms | 0.07 ms | 0.07 ms | 0.11 ms | 0.92 ms | 14 ms |
| 1,000,000 (22 MB) | 33 ms | 723 ms (166 idle frames) | 0.076 ms | 0.16 ms | 0.06 ms | 0.07 ms | 0.10 ms | 0.97 ms | 134 ms |

Typing, scrolling and Ctrl+D do not grow with the text. Before two fixes,
typing cost 0.29 ms. The minimap made a 270 KB picture again for each key,
and the paint tokenized each line twice. Now the minimap is in tiles and
the paint keeps the tokens of each line.

Not done yet: wrapped lines, tab stops, drawing inlay hints, embedded
languages and find across line breaks.

### 2.11 Language servers (`rf-lsp`)

`rf-lsp` is a client of the Language Server Protocol (LSP). It connects
code editors to language servers such as rust-analyzer and clangd. It
uses only the editor's public API (section 2.10). Guide: the "Language
servers" section of `docs/guide/code-editor.md`.

- **Transport.** Each server is a child process (`std::process`, the
  same code on every OS). Messages are JSON-RPC 2.0 with a
  `Content-Length` header (`rf_lsp::framing`). Three worker threads do
  the slow work: one writes to stdin, one reads stdout and parses the
  JSON, one reads stderr into a log. Parsed messages go to the UI thread
  through a channel. A wake callback starts the event loop, as for asset
  files. So the UI thread never waits on a pipe and never parses a big
  answer.
- **JSON.** `rf_util::Json` is the one JSON value of the workspace: a
  parser and a writer with no dependencies. The inspector protocol and
  the rf-trace tests use the same type.
- **Documents.** The editor's change events become incremental
  `didChange` ranges. All changes until the next update go out as one
  message. Before a request, the client sends the changes it holds, so
  the server always sees the editor's text. A server that wants whole
  texts gets them.
- **Positions.** The client offers UTF-8 and UTF-16 columns. UTF-8
  columns are the editor's byte columns, so nothing is converted. For
  UTF-16, the editor's helpers convert. Semantic tokens are decoded with
  one walk per line, so a line with many tokens costs its length.
- **Stale answers.** Each request keeps the editor document's version.
  For hover, signature help, semantic tokens and formatting, an answer
  for an older text is dropped. A newer request of the
  same kind sends `$/cancelRequest` for the older one. An edit cancels
  hover, signature help, token and code action requests of that file.
- **Completion feels instant.** The editor filters the list while the
  user types, so one request per word is enough. At the same word, the
  last list shows at once. A new word that is not a member shows the
  last list of names. The server's answer then replaces the list. Each item
  keeps its own range: the editor's `CompletionItem` has `replace_start`
  and `replace_after` (bytes after the caret), which stay right while
  the user types. `CodeEvent::CompletionAccepted` lets the client add an
  item's imports (`completionItem/resolve`).
- **Edits.** Formatting, rename and code actions go in through
  `code::apply_edits`: one undo step in each file. A rename changes every
  open file it touches. The client reports the files that are not open.
- **Crashes.** A server that ends without being asked starts again after
  0.5 s, then 1, 2, 4 s and so on, up to 30 s. It gets its open files
  again. After 6 crashes in a row it stays off.
- **Configuration.** A small TOML-like file maps languages to servers.
  The app's config folder has one, and the workspace can have one. If
  the program of a built-in server is not on `PATH`, that server does
  not run. The
  workspace file cannot set a command: opening a folder must never run a
  program that the folder names.
- **Tests.** A fake server (`crates/rf-lsp/fake/server.rs`) answers from
  a script and logs what it gets. The tests run it as a child process,
  with real editors in a headless Ui. If rust-analyzer or clangd is
  installed, an opt-in test runs it.

Measured on a Ryzen in release mode: a typed character with its
`didChange` costs 12 µs on the UI thread, in a file of 100,000 lines as
in a small one. From Ctrl+Space to the list takes 2 ms with the fake
server. clangd answers a hover in 2 ms.

**Completion for RFML and CSS (`rf-complete`).** One provider answers
completion and hover requests for markup and CSS. The code editor uses
it through `rf_complete::Assist`, other editors through the language
server in `rf-lsp` (`serve`, the program `rfml-language-server`). Guide:
"Completion for RFML and CSS" in `docs/guide/code-editor.md`.

- **The live UI is the source.** Types, attributes and CSS properties
  come from the type registry (reflection, section 2.2). Variables,
  classes and parts come from the loaded stylesheets, action names and
  data paths from the running tree, file names from the asset source.
  So a widget of a plugin completes like a built-in one, with no list
  to keep in step.
- **One catalog per registry.** The registry is copy-on-write: a
  registration makes a new `Arc`. The provider keeps the catalog with
  the `Arc` it was made from and makes a new one when the UI has
  another. The names of the stylesheets are kept the same way.
- **Text in, lists out.** The provider takes a text and a place. It
  builds no tree: it finds the place with a scan (a tag, an attribute,
  a value, a selector, a declaration). The editor glue gives it at most
  64 KiB before the caret, so a request costs the same in any file.
- **Decorations are drawn only.** The code editor asks a `LineDecorator`
  for the color values and numbers of the lines in view. A color gets a
  square before it. The square takes room in the line, but only in the
  picture: columns, offsets, selections and events are those of the
  text. The color picker and a drag on a number change the text with
  normal edits; the edits of one picker or one drag are one undo step.
- **The engine reads what the squares show.** `oklch()` and `oklab()`
  were added to the color parser for this, so a value with a square is
  a value the app shows.
- **Lean.** Nothing is in the core but four small getters
  (`Ui::stylesheets`, `Ui::data_paths`, `Ui::svg_size`,
  `named_colors`). An app with no editor does not link the crate.

Not done yet:

- drawing inlay hints;
- snippets with placeholders (an item goes in as plain text);
- file operations in a rename (create, rename, delete);
- pull diagnostics (`textDocument/diagnostic`);
- edits to files that are not open.

### 2.12 The terminal widget (`rf-terminal`, 2026-11-30)

The emulation is `rf-term` (no UI). `rf-terminal` is the view (rows of
nodes, box drawing, images, links, selection, the mouse) and the session
that joins the two, as the `<terminal>` element. It was the view of
`apps/vterm`; vterm is now a thin app around one `<terminal>`.

- **Two modes.** With `command` the terminal runs the program on a pty
  (ConPTY on Windows). Without it the app carries the bytes: it writes
  what its transport read with `rf_terminal::write`, and keys, pastes and
  the terminal's answers come out as `term.input` actions. This is the
  mode for SSH, serial ports and remote shells, and the only one on the
  web (it has no pty; a `command` there sends `term.error`).
- **Everything else is an action**: `term.resize`, `term.title`,
  `term.bell`, `term.link`, OSC 52 clipboard requests, `term.exit`. No
  callbacks, as everywhere.
- **Cost follows the output.** A hook (`UiHook::before_update`) parses the
  output before each update, at most about 12 ms per frame, so one layout
  shows it; only rows that changed are built again.
- **CSS styles it**: the colors are `--rf-term-*` variables, the font is
  `font-family` and `font-size`.
- **Every binding** has it: `rfEnableTerminal` and the `rfTerminal`
  functions (group `node.terminal`) in the C library's `widgets` feature.
- `examples/ssh-client` is a sample SSH client on the app mode. It is a
  Cargo project of its own, outside the workspace, because it uses crates
  from crates.io (russh, tokio); the library itself still has none.

### 2.13 Video (`rf-video`, 2026-12-01)

Video is an optional crate. The core does not use it and does not grow:
without `rf_video::install` the HTML preset's `<video>` stays the
placeholder that shows the poster. Phase 1 plays pictures only (no sound).

- **One element, driven by properties.** `rf_video::install(&mut ui)`
  registers the type `video` as a native widget, before the HTML preset
  is turned on (the preset keeps a name that is already a type, as it does
  for rf-widgets). The attributes are HTML's: `src` (or a `<source>`
  child), `poster`, `autoplay`, `loop`, `muted`, `controls`, `preload`,
  `playsinline`. The DOM properties are node properties: `paused`,
  `current-time` (set it to seek), `playback-rate`, and, set by the
  player, `duration`, `ended`, `video-width`, `video-height`,
  `ready-state`. So markup, bindings, CSS selectors and every language
  binding control a video with the calls they have. For code there is one
  function with an info struct: `rf_video::video(ui, node, &VideoInfo)`
  (command: query, play, pause, seek, rate) returns a `VideoState`.
- **Events are actions**: `on-loadedmetadata`, `on-playing`, `on-pause`,
  `on-ended`, `on-timeupdate` (at most 4 per second, as browsers do) and
  `on-error`, sent like the animation events (`motion_events.rs`): a
  named handler is an action, a handler in braces runs at once.
- **Decoders are providers**, as in rf-image. `Provider::open(&Source)`
  gives a `Decoder`: `info`, `seek(time)`, `next_frame(&mut Frame)`. A
  decoder is a pull source and knows nothing of clocks. The providers of
  a UI are asked in order; an app or a plugin can add its own.
  - built in: AVI with uncompressed RGB frames or Motion JPEG (rf-image's
    decoder). Small, the same on every platform and the web, so tests
    and samples run anywhere. `rf_video::avi::Writer` writes such a file.
  - Linux: GStreamer, opened at run time (`rf-syslib`, like PipeWire in
    rf-audio). No link-time dependency: a build needs no GStreamer, and
    an app on a machine without it shows the poster and sends `error`.
    The pipeline is a `playbin` that plays only the pictures (`flags=1`,
    so the sound is not decoded) into `videoconvert ! appsink` with
    `sync=false`: the decoder runs ahead as far as the small queue
    allows, the UI clock decides what shows. (`uridecodebin` with video
    caps fails on a file that also has sound.)
  - Windows: Media Foundation's source reader (`IMFSourceReader`,
    `ReadSample`), the same pull model. Stub in phase 1.
  - macOS: AVFoundation (`AVAssetReader` for files,
    `AVPlayerItemVideoOutput` for streams). Stub in phase 1.
  - web: the browser plays (`HTMLVideoElement`); its picture is copied
    to a texture (`copyExternalImageToTexture`). It is not a `Decoder`:
    the browser owns the clock. Phase 2; the built-in decoder is built
    for the web now (inside the update: the web has no threads).
- **The UI clock is the media clock.** The player keeps an anchor (media
  time at a UI time) and the rate; the media time is worked out from
  `Ui::now`, never counted per frame. So `set_time` in a test moves a
  video like an animation, a rate change or a pause is a new anchor, and
  a video that was hidden for a minute is at the right place when it
  shows again. When the decoder has no frame yet (start, seek, a slow
  network), the clock stops until one arrives.
- **Threads.** One worker per open video decodes into a queue of 3
  frames and sleeps when it is full. A seek bumps a generation number, so
  frames of the old position are dropped. With `loop` the worker starts
  again at the end by itself, so a loop has no gap. Without threads (the
  web, tests that want exact frames) the same pump runs inside the tick.
  Before the video plays, `preload` sets the queue: `metadata` decodes
  the first frame only, `auto` (the default) up to a second of frames
  (at most 8 MiB), so a clip that is held starts with no wait; playing
  makes it at least 3.
- **Wake-ups follow the video.** A playing video sets one timer
  (`WidgetCx::request_tick_at`) for the time its next frame is due, so
  the loop wakes 24 times a second for a 24 fps video, not at the rate
  of the display. When the timer fires, the widget asks for a frame
  (`request_frame`), which the engine gives only to a widget that can be
  seen: a hidden or scrolled-away video gets none, sets no new timer,
  pops no frames (the worker sleeps on its full queue) and costs nothing.
  Only a video that does not loop keeps one timer, for its `ended`. A
  paused or ended video has no timer at all.
- **Memory.** The frame buffers go around: the widget hands the buffer of
  the frame before the last one back to the worker (4 or 5 buffers per
  video, no allocation per frame). A frame is an `rf_render::Image` with
  a stable id and a new version, so the renderers draw it through the
  path for pictures that change every frame (no new texture per frame).
  The picture is placed with `object-fit` and `object-position` by the
  same code as an image. Phase 2: frames in YUV (NV12) straight to a
  texture of their own, without the CPU copy and scale.
- **When it cannot play** (no decoder, a broken file, no GStreamer) the
  widget draws nothing, so the poster or the colour behind shows, and
  sends `error`. The poster is an `img` child: the preset makes it from
  the `poster` attribute; the player hides it when the video plays or
  was moved and has a picture, as a browser does.
- **Sound** is left out in phase 1: every video plays as if `muted`.
  Phase 2 gives the decoder's sound to an rf-audio mixer channel and
  takes the media clock from the sound device while sound plays.
- **C and the bindings** (phase 2): `rfEnableVideo(ctx)` in a `video`
  feature of the C library, like `rfEnableTerminal`. Nothing else is
  needed, because a video is controlled by properties and actions.

## 3. The C ABI and the spec

`spec/renderfi.rfspec` is the single source of truth. `cargo run -p rf-gen`
regenerates:

| output | purpose |
|---|---|
| `include/renderfi/renderfi.h` | C header (also usable from Swift, Zig, …) |
| `crates/rf-plugin/src/abi.rs` | `repr(C)` types, `PFN_*` types and the table of every function, shared by rf-capi and the plugins written in Rust |
| `crates/rf-capi/src/generated.rs` | the stubs of features that are off, and the `rf_check_signatures!` compile-time check |
| `include/renderfi/renderfi_plugin.h` | the header of plugins written in C: one source builds static or as a shared library that calls the API through `getProcAddress` |
| `crates/rf-core/src/builtin.rs` | built-in types, properties and stable atoms |
| `docs/api.json` | schema for tools, AI and dynamic bindings (`rfGetSchemaJson`) |
| `bindings/python/renderfi.py` | Python `ctypes` binding (exact C signatures) and objects (`Context`, `Node`, the parts) |
| `examples/swift/Sources/RenderFi/RenderFi.swift` | Swift wrapper made by rules: enums, `Node`, `throws`, closures |
| `spec/renderfi.abi`, `crates/rf-capi/tests/abi_check.c` | the ABI manifest and the C file that checks the header against it |
| `include/renderfi/renderfi.hpp` | C++17 wrapper made by rules: RAII context, `string_view`, return values, `std::vector`, exceptions, a class per handle (owning ones for `RfApp` and `RfWindow`), `rf::NativeWidget` |

`cargo run -p rf-gen -- --check` fails if any generated file is stale (CI).

**Binding rules**, enforced by the generator so that every language can bind the API:

- no unions, no varargs, no bitfields, no structs passed by value;
- fixed-width integers; enums are `int32_t` and flags are `uint32_t` (Vulkan
  style: `FlagBits` enum plus a `Flags` typedef);
- strings are UTF-8 pointer plus length;
- every parameter is marked in/out/inout and optional, with `len=` links for
  arrays and a documented lifetime for returned pointers;
- every struct that can grow starts with `sType` and `pNext`; enum values
  from `RF_EXTENSION_ENUM_BASE` (1000000000) up are kept for extensions;
- errors are only result codes (panics are caught at the boundary and return
  `RF_ERROR_INTERNAL`);
- handles: dispatchable ones are opaque pointers; nodes are 64-bit
  generational ids, safe to store in any language.

Bindings are generated (C now, Rust next, then one garbage-collected language
such as C# in CI to test the callback and lifetime rules). Dynamic languages can
also bind at runtime from `rfGetSchemaJson` plus reflection.

**Apps and windows from C** (0.2.3). `rfCreateApp`, `rfCreateWindow`,
`rfRun`, `rfPollEvents` with `rfRenderWindow`, `rfWakeApp`, `rfQuit` and
`rfNextAppEvent` put rf-app behind the spec (`crates/rf-capi/src/app.rs`).
Nothing is done twice:

- a window is an `rf_app::AppWindow` whose `WindowUi` is the context's
  `Ui`. `WindowUi` is the small trait that lets an `AppWindow` show a `Ui`
  it does not own and route input through rf-widgets; its
  `after_update` is the same code as the end of `rfUpdate` (the widgets
  follow, the actions the update made are queued, the destroy callback
  runs);
- the loop sleeps in `Platform::wait_events` for the shortest of
  `AppWindow::timeout` and `RF_AUTOCLOSE_MS`, so an
  idle C app uses no CPU, like a Rust one;
- the renderer choice (`Renderer::new`, one GPU device shared by all
  windows), the screen reader bridge, the desktop services, the clipboard
  (`rf_app::ClipboardHost` in each `AppWindow`: the UI's copy, cut and
  paste requests from the keys, the edit menu and screen readers) and the
  developer tools (`rfInstallTools`: add-ins of the context's `Ui`, which
  `AppWindow` serves by itself) are rf-app's.

What the C API adds: window and app events become `RfAppEvent`s (close
requests, sizes, scale, focus, appearance, file drops on the window, URLs
from the OS, clipboard text, file dialog answers), input actions go to the
window's context (`rfNextAction`), and `rfRun` calls a frame callback once
per turn, between the events and the drawing. App and window functions are
`owner` (the app's thread, the main thread on macOS); while the app hands
out events or draws, they return `RF_ERROR_BUSY` to engine callbacks, so a
window is never changed while it is in use. rf-platform has the window
operations this needed on every backend: size, minimum size, position,
show and hide, focus, fullscreen, and no decorations.

Versioning follows Vulkan: `RF_MAKE_VERSION(major, minor, patch)`. A context
accepts callers written against any version with the same major version and an
older or equal minor version (while the major version is 0, the same minor
version). rf-gen also writes `spec/renderfi.abi`, the ABI manifest: every
struct size and field offset (64-bit), enum value and function signature.
The C compiler (`crates/rf-capi/tests/abi.rs`) and the Rust compiler
(asserts in `generated.rs`) check the header and the FFI types against it,
and rf-gen refuses a changed manifest without a new version and a note in
`spec/ABI-CHANGES.md`. Loaders find functions by name with `rfGetProcAddress`.

### 3.0.1 Objects in the bindings (2026-11-30)

A flat list of 350 functions is hard to read in a completion list: plugin
functions sat next to `setProperty`. The bindings now sort the functions into
objects, as a browser sorts its API (`document`, `Element`, `Intl`,
`localStorage`). Every function of the spec has `group=<path>`; a `group` line
says what the group holds and which words its method names drop. C stays flat.

- `ui` is the context class; its parts (`ui.styles`, `ui.data`, `ui.assets`,
  `ui.net`, `ui.engine.plugins`, `ui.tools`, ...) are views that hold only the
  context handle: a member in C++, a computed property that gives a struct in
  Swift, an attribute made once in Python, the context pointer as a type of
  its own in AngelScript. No call through a part allocates.
- `node` is a node handle and its context (16 bytes) with the methods of one
  node; its parts (`node.tree`, `node.scroll`) are views of the same two
  handles. A node function marked `also=ui` is a method of the document too,
  with node 0 (`ui.querySelector`).
- The other handles (`App`, `Window`, `Widget`, `Painter`) are classes as
  before; a group without a handle (`trace`, `library`) is a namespace.
- rf-gen checks every function has a group, no group has more than 30 methods,
  no method name is a keyword of a binding language, and the guide's table
  names every group (docs/guide/c-and-bindings.md#objects).

**The plan for Rust** (not done yet; the Rust `Ui` has about 900 public
functions in `crates/renderfi`). The same grouping fits Rust without a cost:

1. Views that borrow the `Ui`: `ui.styles()` gives `Styles<'_>(&mut Ui)`,
   `ui.assets()`, `ui.net()`, `ui.tools()`, `ui.engine().plugins()`, with
   `#[inline]` methods that call what `Ui` does today. A view is a pointer on
   the stack; the compiler removes it.
2. `ui.node(id)` gives `NodeMut<'_> { ui: &mut Ui, id: NodeId }` and
   `ui.node_ref(id)` a `NodeRef<'_>` over `&Ui` for reads: `set`, `get`,
   `layout`, `parent`, `children`, `append_child`, `query_selector`. The
   flat `ui.set(node, ...)` stays the hot path that the views call.
3. Move one group at a time, in the order of the table: the engine groups
   first (plugins, scripts, types, owners, tools), as they crowd the list most
   and have the fewest callers; then styles, assets, data; the node methods
   last. Each step changes the examples, the guide and the skills with it (no
   compatibility shims: nothing is released).
4. Use the spec's groups as the list: a test in crates/renderfi can read
   docs/api.json and check that each group has its Rust view, so the C and
   the Rust shapes stay the same.

### 3.1 Plugins

A plugin adds widget types, providers and functions (guide:
`docs/guide/plugins.md`). Decisions:

- **One plugin, two link modes, chosen at build time.** Static: a crate
  dependency (Rust) or a static library (C) that the app installs with
  `rfInstallPlugin`. Dynamic: a shared library and its `.rfplugin` manifest,
  loaded with `rfLoadPlugins`. A plugin calls the API through the table its
  entry loads with `getProcAddress`, so the same code runs both ways and a
  plugin library has no renderfi code of its own.
- **The owner is the plugin.** Unload is `rfDestroyOwner`; hot reload is
  mark and sweep of the owner. The types of an owner that goes are retired
  (`TypeInfo::retired`): ids stay for a later reload, and tools such as
  completion skip them.
- **Libraries are never closed.** The render thread and the image workers
  may still hold a provider of the old code; a reload opens a copy of the
  file instead, so the new build runs.
- **Providers replace core parts behind a trait.** `rf_text::TextProvider`
  (rf-text's `Font` is the default one) is a face of a family; the font code
  looks for a provider only where a font file has no data of its own, so a
  collection without providers runs none of it. Image codecs are rf-image's
  `DecoderProvider` and `EncoderProvider`. The C API has one function and
  one info struct with callbacks for each kind (`rfAddTextProvider`,
  `rfAddImageProvider`).
- **Functions of plugins.** A plugin spec has the syntax and the marks of
  the core spec. rf-gen writes the plugin's header, a call with values for
  each function (`RfFunctionCallFn`) and its registration. Static: rf-gen
  merges the specs into one header and binding set. Dynamic: the registry
  (`rfRegisterFunction`, `rfEnumerateFunctions`) gives script hosts the
  argument types, and one generic trampoline per host calls any function.

## 4. Rendering

- **Display list.** Plain data in logical pixels: rects (solid or gradient,
  rounded), borders, glyph runs, paths, images, shadows, clips and
  transforms. Layers come next. Every backend consumes the same list.
- **Nested lists.** `Cmd::List { list: Arc<DisplayList>, offset }` draws
  another list in place, moved by `offset`. Cached drawings (a native
  widget's paint, a canvas drawing) go into the frame's list as this one
  command: nothing is copied, and scrolling only changes the offset.
  - The meaning is fixed by `DisplayList::flatten`: the picture is the same
    as with the nested commands copied and moved. Tests check both backends
    against it, pixel for pixel.
  - Both backends walk the nested list where it is (a recursive call with
    the offsets added up); the GPU builder makes the same instances as for
    the copied commands.
  - Inside a `PushTransform` coordinates belong to the transform, so there
    an offset is one more (moving) transform. Clips and transforms open
    around the command apply to the nested list. A nested list closes what
    it opens.
- **Transforms.** `PushTransform` / `PopTransform` wrap a group of commands
  in an affine transform; groups nest. A list without them is drawn exactly
  as before, at the same speed.
  - fatmap applies the transform to its canvas.
  - On the GPU the group's entry in the clip table carries the matrix.
    Rectangles, borders, shadows and images stay in their own pixels: the
    vertex shader moves the corners, the fragment shader maps each pixel
    back and evaluates the shape there, so edges are sharp at any angle.
  - Glyphs and paths: for a transform that stays, fatmap draws them for
    that exact transform (sharp, cached). The display list marks a transform
    that is animating; its glyphs and paths reuse the untransformed sprites
    with bilinear filtering, so an animation draws no new sprites.
  - A transform that only moves and does not animate is no transform for
    the GPU builder: its commands are moved, like a nested list. Text
    inside stays on the pixel grid, hinted and LCD (fatmap has the same
    rule).
  - Rounded clips keep their corners through any transform: a clip entry
    says in which pixels the rounded clip was pushed (the inverse of the
    transform of that moment), and the fragment shader looks at the
    rounded rectangle from there.
  - Images: an image larger than an atlas page is cut into tiles. Each
    tile holds one texel of its neighbors and says which edges it shares,
    so a filter reads across the edge and each pixel belongs to one tile:
    no seam inside a rotation. An image shown smaller than it is, is read
    from a smaller copy (`rf_render::mip`, on the CPU, for fatmap and for
    the atlas alike). `Cmd::Image` has an opacity; the sprite's tint
    carries it.
  - The fragment shader is compiled twice from one source. Batches with a
    transform use the variant with the transform code; all others use the
    plain one. (The code alone made every pixel about 10% slower, used or
    not.) A frame with a transform needs no extra draw call.
  - Limits are listed in `rf-render::gpu` (a plain clip that is itself
    rotated acts as its bounding box inside a further nested transform).
- **fatmap (CPU).** Vendored at `third_party/fatmap`, built by `build.rs` with
  the system C compiler (no `cc` crate). It renders deterministically on every
  thread count and SIMD level, which makes it the reference for golden tests,
  headless CI and the AI self-check loop, and the fallback when no GPU is
  available.
- **GPU backends render everything natively.** fatmap is only the
  reference: CI, headless rendering, golden tests, and machines without a
  usable GPU.
  | OS | backend |
  |---|---|
  | Linux | Vulkan |
  | Windows | D3D12 |
  | macOS, iOS | Metal |
  | Android | Vulkan (GLES 3 fallback for old drivers) |

  There is no wgpu: each backend is thin. The API-neutral work lives once in
  `rf-render::gpu`: display list → instanced quads (rounded rects and borders
  drawn with SDF in the shader), glyph and path atlases (rasterized by
  fatmap, uploaded), and clips. A backend only uploads and draws. A
  volatile path (a live chart, a canvas drawing set again, a wire being
  dragged) with a stroke of one color is not rasterized at all: each
  straight piece of it is one instance (`KIND_LINE`), and the shader
  covers each pixel from its distance to the stroke, with the joins and
  caps (`rf-render/src/lines.rs`, which is also the CPU reference of that
  math). A line that changes in every frame then costs its instances, no
  sprite and no atlas upload. A volatile path that is not drawn as pieces
  (a fill, a dash) and comes again the same in the next frame is kept
  in the atlas like any other path. UI shaders
  are written once in GLSL, compiled to SPIR-V offline (`.spv` files are
  checked in), and translated to HLSL for D3D12 (`shaders/hlsl/`), MSL for
  Metal (`shaders/msl/`) and WGSL for WebGPU (`shaders/wgsl/`) by our own
  small translator, rf-shadergen (`cargo run -p rf-shadergen`; the
  generated files are checked in too). It reads a part of GLSL and keeps
  every expression as it is, so each backend computes the same operations
  in the same order. The HLSL and MSL of the 3D shaders (mesh3d.vert,
  mesh3d.frag) are still translated by hand; such a translation keeps the
  functions of the GLSL, and the list is at the head of each translated
  file. Their WGSL comes from rf-shadergen, which knows `mat4` for
  `mat4 * vec4` (WGSL only) for this.

  WebGPU draws 3D scenes with the same passes as Vulkan
  (`rf-webgpu/src/mesh3d.rs`). What differs: WebGPU has no dynamic
  culling and depth states, so there is a pipeline for each state; push
  constants are a uniform buffer at a dynamic offset (256 bytes per draw,
  filled for all draws of a frame before the frame); and all textures of
  a pass have one size, so the multisampled and depth textures are made
  per view size and freed when no frame used them for three frames.
  Deno's WebGPU draws the test views of `examples/web_3d` (`web-3d-views`)
  with the same bytes as rf-vulkan.

  The frame code is shared too: `rf_render::gpu::GpuRenderer<D>` over a
  small `Device` trait. `GpuRenderer` holds the builder, the frame slots,
  the atlas page textures, the pool textures of effect layers, the render
  targets, the reads of target pixels and the offscreen picture, and it
  records every frame in one order (`record`): uploads, target fills and
  mipmaps, target reads, the frame's data, then the steps (passes into
  pool textures, copies, the pass into the attachment), and a tool's
  overlay last in a zone of its own. A backend implements `Device`: make
  and free textures and buffers, upload atlas regions, begin and end a
  pass, bind, draw, copy, copy pixels into a read buffer, submit, acquire
  a window image and present it (with the `PresentHook` that Wayland
  needs). `rf_vulkan::VulkanRenderer` is `GpuRenderer<VulkanDevice>`, and
  so on: a feature of a frame (target read-back, the present hook, the
  overlay) exists on every backend or on none. Tests of the frame code run
  with a device that only writes down its calls
  (`rf-render/src/gpu/renderer_tests.rs`), so Direct3D 12 and Metal get
  the same order of calls as the backends that run here.

  What does not touch a GPU API is shared as well (`rf-render::gpu`): the
  numbers of a frame, frame pacing, which pipeline and textures a batch
  uses and its draw call, the layout of atlas uploads, the bookkeeping of
  render targets and which of them a frame fills, the mesh cache and the
  per-draw data of the 3D pipeline, and the GPU zones of the profiler.
  The GPU tests are written once (`crates/rf-render/tests/gpu/`) and each
  backend runs them.
- **Metal (macOS, iOS)**: `crates/rf-metal`, the same API as rf-vulkan.
  Metal is called through the Objective-C runtime with no crates, and only
  with public API (App Store rule). Apple GPUs share memory with the CPU:
  frame data is copied once into the buffers the GPU reads, atlas texels go
  straight from the CPU page into the texture, a read-back is one copy. The
  shaders are compiled when the renderer starts, or ahead of time to a
  metallib (`scripts/compile_metal_shaders.sh`). See
  `docs/platforms/macos.md` for the test checklist.
- **Direct3D 12 (Windows)**: `crates/rf-d3d12`, the same API as rf-vulkan.
  COM interfaces are declared by hand (no crates) and the DLLs are opened
  at run time through rf-syslib. The HLSL shaders are compiled with
  `D3DCompile` when first needed and kept in a cache, or ahead of time
  (`scripts/compile_shaders_hlsl.ps1`). LCD text always works (dual-source
  blending is part of Direct3D). `scripts/check_hlsl_on_vulkan.sh --run`
  tests the HLSL on a Linux machine: it runs the rf-vulkan tests with the
  HLSL shaders. See `docs/platforms/windows.md` for the test checklist.
- **Hybrid.** On GPU backends, fatmap rasterizes glyphs, icons and complex paths
  into atlases on worker threads and the GPU composites them. That removes the
  need for a GPU path renderer early on.
- **Blending convention.** Blending happens on sRGB-encoded values, like CSS and
  browsers, on every backend, so CPU and GPU screenshots match.
- **Android.** The GPU surface is lost whenever the app goes to the background,
  so every GPU resource must be rebuildable from CPU-side data.

### 4.0 Render targets, custom renderers and 3D

A **render target** is a named texture the GPU backend owns. `<image
src="name"/>` shows it exactly like app pixels (fit, clip, corner radius),
so the UI does not care where the pixels come from.

- **UI side** (`renderfi/src/targets.rs`): `Ui::create_target(name, w, h)`
  (device pixels) makes the image of the target. In the display list it is
  a normal `Cmd::Image` whose image is `Image::target(name, w, h)`: no new
  command, no new paint code.
- **Backend side** (`rf_render::gpu::RenderTargets`, the same trait for
  Vulkan, D3D12 and Metal): the backend makes the texture when a frame
  shows the target, and makes it again when the size changes. The shared
  builder emits one `KIND_TARGET` quad; its batch names the target where a
  color page would be, so the UI shader gets one more branch and no new
  pipeline.
- **Ways to fill a target:**
  1. *A display list* (UI to texture: thumbnails, cached panels, effects):
     `render_to_target(name, list, ...)`. From the UI:
     `Ui::render_node_to_target(name, node, ...)` paints one subtree. The
     CPU renderer draws such waiting lists itself in `render_into`; a GPU
     app takes them with `Ui::take_target_jobs` and calls
     `run_target_job` for each.
  2. *A 3D scene* with the built-in pipeline: `set_target_scene(name,
     Scene3d)`. `Scene3d` (`rf_render::scene3d`) is a camera, the lights
     and a list of draw calls (mesh, model matrix, color, style, texture). The
     CPU (`Soft3d::render`) and the GPU (`rf-vulkan/src/mesh3d.rs`: 4x
     MSAA, depth) draw the same scene to the same picture, so an app
     writes its view code once (`apps/modeler/src/views.rs`). See "3D draw
     styles" below.
  3. *App code* (bring your own engine): `set_target_renderer(name,
     callback)`. The callback gets the backend's native handles. On Vulkan
     that is `rf_vulkan::TargetPass`: instance, physical device, device,
     queue family, the frame's command buffer, the target's image, view,
     format and size, and the frame index. Each backend has its own pass
     type (the trait's `Pass`); the rest of the API is the same everywhere.
- **Dirty targets.** A scene or a callback runs only in a frame that shows
  its target while the target is dirty (`mark_target_dirty`, a new scene,
  a new size). It runs inside the frame's command buffer, before the UI
  pass. A frame without dirty targets does no target work, and a UI
  without targets pays nothing.
- **Opacity.** The opacity of the image node (and of the nodes above it)
  fades a target like app pixels, on the CPU and on the GPU: the quad's
  tint carries it.
- **Mipmaps.** A target's texture has all mip levels; only the first is
  drawn into. A frame that shows a target smaller than it is makes the
  smaller levels once after each fill, on the GPU: Vulkan scales level
  into level (`vkCmdBlitImage`), Metal has a command for it
  (`generateMipmapsForTexture:`), Direct3D 12 has none and draws each
  level from the one before with the UI pipeline. The quad then reads
  with trilinear filtering. Which targets need it is shared code
  (`TargetTable::fill_shown`). A target shown at its size or larger (the
  modeler's views) never pays for this.
- **3D lighting** uses the normal matrix (`soft3d::normal_matrix`), so a
  model stretched along one axis is lit right, on the CPU and in the
  three shader languages.
- **3D draw styles.** A draw call has a `DrawStyle` (`rf_render::scene3d`).
  It is the smallest set of switches a modeler's viewport modes need
  (wireframe, solid, material preview, x-ray, grid, selection outline,
  vertex dots), and it is general: nothing in it knows about a modeler.
  - `shade`: `Flat` (the color as it is), `Lit` (ambient plus one light),
    `Studio` (the scene's ambient color, the key light, a fixed fill
    light and a highlight of strength `specular`) or `Matcap` (a fixed
    clay look from the normal in the view; no light). Lighting is per
    vertex and in view space. `Scene3d::light` is a direction in the
    world, or in the view when `light_in_view` is set (a head light).
  - `primitive`: `Triangles`, `Lines { width }` (two indices per
    segment) or `Points { size }` (one dot per index). Width and size
    are device pixels and do not change with the distance.
  - `cull` (`None`, `Back`, `Front`), `depth_test`, `depth_write`.
    Blending is always premultiplied source-over, so a color with alpha
    and `depth_write: false` is an x-ray look.
  - `depth_bias`: `z -= depth_bias * w` in clip space. Lines that lie in
    faces get a small positive bias; faces that only hide lines
    (hidden-line wireframe) a small negative one.
  - `inflate`: moves each vertex of a triangle mesh this many pixels
    along its normal as it shows on the screen. With `cull: Front` and
    one color this is an outline of constant width around a mesh.
  - A mesh can have a color per vertex (`Mesh::colors`); it is multiplied
    with the color of the draw. (`Mesh::uvs` is there for textures later.)
- **One vertex stage for all styles** (`rf_render::mesh3d`). The vertex
  shader has a mode word: it shades, or it moves the corners of a line or
  a dot, or it inflates. The fragment shader only premultiplies. The same
  functions exist in GLSL, HLSL, MSL and in Rust (`vertex_stage`): the
  CPU renderer runs the Rust ones and gives fatmap vertices that are
  already in clip space, so all four paths do the same maths. A test
  compares the names of the functions and the values of the constants in
  the four files. Per draw call 128 bytes change (`MeshPush`: the
  matrix, three rows whose meaning depends on the mode, color, ambient
  color, mode, depth bias): Vulkan push constants, Direct3D root
  constants, Metal vertex bytes.
- **Lines and points are quads** that the vertex stage turns to the
  screen. The shared code expands a mesh once, when it is uploaded: four
  vertices per line segment (each knows the other end and its side) or
  per dot (each knows its corner), six indices each. So 100 000 dots or
  100 000 lines are one draw call of the same triangle pipeline, with no
  work per dot on the CPU in a frame (about 0.6 ms for both on a laptop
  GPU at 800 x 600, see the test `scene3d`). The mesh cache keys on the
  mesh pointer and the kind of primitive. A line is cut at the near plane
  in the vertex stage before its direction on the screen is found, so a
  grid line that passes behind a perspective camera draws right. Edges
  are smoothed by the 4x MSAA of the pass.
- **States.** A vertex has 36 bytes: position, normal, texture
  coordinates, color. The three states that are not shader work (culling,
  depth test, depth write: `MeshState`) are dynamic state on Vulkan (core
  in 1.3), up to 12 pipeline states made on first use on Direct3D 12, and
  a cull mode plus four depth-stencil states on Metal. A draw without the
  depth test compares with "always", so it can still write depth.
- **Exact colors and picking.** `Scene3d::samples` is 4 or 1. With 1
  nothing is smoothed, so a flat draw with alpha 255 puts its exact 8-bit
  color into the target (the target is BGRA8 UNORM, not sRGB; source-over
  with alpha 1 writes the color as it is). An app draws object ids as
  colors into a target that no frame needs to show and reads the pixel
  under the pointer. On Vulkan such a scene is drawn straight into the
  target with a one-sample pipeline and depth image. Direct3D 12 and Metal
  still draw every scene with 4 samples. The CPU and the GPU agree on all
  pixels but a few on edges (the rasterizers place vertices on grids of
  different fineness); the colors themselves are the ids.
- **Reading a target back.** `RenderTargets::request_target_pixels(name,
  rect)` gives a ticket and returns at once. The next frame of any kind
  fills the target if it is dirty (also when it does not show it), then
  copies the rectangle into a host-visible buffer. `take_target_pixels`
  hands out the pixels (straight 0xAARRGGBB) once the fence of that frame
  has signaled; it asks the fence and does not wait. Nothing stalls: an
  answer comes one frame later (about 0.05 to 0.5 ms after the request in
  the test, for 5 x 5 and for 64 x 64 pixels). A target that was destroyed
  or never filled answers with no pixels. The rules (tickets, which frame
  holds which read, a frame that was never submitted) are shared code
  (`TargetReads`); only Vulkan implements the two calls so far. The trait's
  defaults say "not supported", and an app then picks on the CPU with
  `Soft3d` and the same scene.
- **Base color textures.** `Draw3d::texture` is an `Arc<Texture3d>`
  (straight 0xAARRGGBB texels). The pixel color is the shaded vertex color
  times the texel. Texels are stored premultiplied and read as the texture
  says: `wrap` (repeat, clamp or mirror, for u and v) and `nearest` (no
  smoothing) or bilinear. There are no mipmaps (the CPU and the GPU would
  pick levels differently). Triangles only. A renderer uploads a
  texture once per `Arc` pointer and frees it some frames after the app
  dropped it (`ArcCache`, the same code as for meshes). The CPU uses an
  fm3d texture. Vulkan has a second fragment shader (`mesh3d.frag` with
  `TEXTURED`), pipeline and layout with one set for the texture, all made
  when a scene first has a texture: a draw without a texture uses the
  pipeline it always used and binds nothing. Direct3D 12 and Metal use
  the textured variant of their hand-written pixel shader (`mesh3d.ps.hlsl`
  with `TEXTURED`, `mesh3d_fragment_textured`). Every backend has one
  sampler for each way to read a texture (18, `rf_render::gpu::sampler_kind`).
  The texture cache belongs to the renderer, not to a target, so the four
  views of the modeler upload a picture once.
- **Materials lit per pixel.** `Draw3d::material` is an `Arc<Material3d>`,
  a glTF metallic-roughness material: factors, five maps (base color,
  metallic-roughness, normal, occlusion, emissive) on the mesh's one set of
  texture coordinates, an alpha mode and double sided faces. For triangles
  that are not inflated it takes the place of the draw's color, texture
  and shade. The lighting is the studio light (ambient, key, fill) in
  linear light: a diffuse part, a Blinn-Phong highlight whose width
  follows the roughness, the occlusion on the ambient part, then the
  emissive light; the exact sRGB curves decode the color maps and encode
  the result. The formula is in the doc of `Material3d`. It is a preview,
  not a full physically based renderer: no environment light, no shadows.
  The mesh has no tangents: the normal map uses a cotangent frame made
  from the screen space changes of the position and the texture
  coordinates. It is built in model space, from the mesh's position and
  normal, and turned to view space with the normal matrix (a gradient
  turns like a normal), so the vertex stage hands only the mesh's own
  position and normal to the pixel stage and the 128 bytes of push
  constants stay as they are. The CPU runs the pixel shader in Rust
  (`mesh3d::shade_material`) as a fatmap fragment program on its batches
  of 2 x 32 pixels: the maps are read for a whole batch with
  `fm3d_sample`, and the changes between pixels come from the 2 x 2
  quads like `dFdx` and `dFdy`. Vulkan has a third pipeline
  (`mesh3d.vert` with `MATERIAL`, `mesh3d.material.frag`); set 0 holds a
  small uniform buffer (`MaterialUniforms`, 64 bytes) and the five maps,
  made once per material `Arc` (`MaterialCache`), with a white texel for a
  map the material does not have. The maps are ordinary textures of the
  texture cache, so a texture used as a base color texture and as a map
  is uploaded once. The sync test checks that the GLSL and the Rust pixel
  shader have the same functions and constants. The pixel shader is
  written once, in GLSL: rf-shadergen makes the HLSL (Direct3D 12), the
  MSL (Metal) and the WGSL from it. For this it knows uniform blocks,
  `texture()` with a sampler per texture, `dFdx`, `dFdy` and
  `gl_FrontFacing`. The vertex stages of HLSL and MSL stay hand-written
  (WebGPU's comes from rf-shadergen); they have a
  `MATERIAL` variant (`mesh3d.vs.hlsl` with `MATERIAL`,
  `mesh3d_vertex_material` in `mesh3d.metal`) whose outputs have the
  names and the order of the pixel shader's inputs (Direct3D links them
  by order and semantic, Metal by name). Direct3D 12: one root signature
  for all 3D draws (b0 the push constants, b1 the material as a root
  constant buffer, t0 to t4 and s0 to s4 one table each, so a material
  needs no contiguous range of descriptors), a heap of texture views and
  a heap of the 18 samplers that belong to the 3D pipeline. Metal: the
  material goes with `setFragmentBytes`, the texels with `replaceRegion`
  when the texture is made. When a texture or a material cannot be made
  (too large, out of memory, no room for a view) the backend prints one
  warning and draws the mesh in its plain color
  (`Material3d::plain_color`). `scripts/check_hlsl_on_vulkan.sh --run`
  draws the material test pictures with the HLSL shaders on Vulkan; the
  MSL and the real Direct3D 12 code are only type-checked here.
  WebGPU has no 3D pipeline yet: the WGSL file waits for it.
- **The end of a target.** `Ui::destroy_target` queues a job like a
  drawing does; `run_target_job` frees the backend's texture. The app
  calls nothing else.
- **Vulkan details.** The texture is a color attachment while it is filled
  and is moved to the shader-read layout before the UI pass, with barriers
  that pass the validation layer's synchronization checks. The 3D pipeline
  shares one multisampled color and depth image between all targets and
  resolves into the target's texture.
- **C API:** `rfCreateTarget`, `rfResizeTarget`, `rfDestroyTarget` and
  `rfRenderNodeToTarget`. The native callback is **Rust-only for now**.
  C windows draw with the GPU now (`rfCreateWindow`), so it can come: a
  function pointer plus user data, with one pass struct per backend.

### 4.3 The frame loop: a clock from the display, and a render thread

`rf-platform/src/backend/frame_clock.rs` (the rules, no OS code),
`rf-app/src/frame_clock.rs` (the app's side), `rf-app/src/render_thread.rs`.
Tests: `rf-app/tests/frame_clock.rs` (virtual clock), `tests/vulkan_frames.rs`
(validation with synchronization checks). Bench:
`cargo run --release -p rf-app --example latency_bench`.

**The clock.** Each window has a `DisplayClock`. The app asks for a frame
(`Window::request_frame`). With no frame on its way to the screen the
answer comes at once; else one `Event::Frame` comes when the display takes
its next frame. Nothing asked, nothing sent: an idle app has no wake-ups
and no timer. A `FrameTime` says when the frame will be on the screen
(`present`), the display's interval and its frame number. The UI clock is
set to `present` for the update (`Ui::set_present_time`), so animations
and scroll motions show the state of the moment they are seen and move by
the same amount every frame, at 60 or at 240 Hz. After a stall there is
one frame for the next display frame, never a burst.

| window system | what drives the clock | time of the frame |
|---|---|---|
| Wayland | `wl_surface.frame` callbacks; `wp_presentation` feedback per frame | the compositor's report: exact time, interval, count |
| X11 | Present extension, `PresentNotifyMSC` (XCB special events next to Xlib, loaded through rf-syslib). Under XWayland a timer at the RandR refresh rate: XWayland answers at once or after 250 ms, not with the display | the server's UST and MSC (the timer: one interval ahead) |
| Windows | the swapchain's frame latency waitable object, waited on with the window messages; without a swapchain a precise timer in step with DWM (`DwmGetCompositionTimingInfo`) | the DWM frame time and period |
| macOS | `CADisplayLink` of the view (macOS 14) in the common run loop modes, at the screen's full rate (`preferredFrameRateRange`; `RF_MAX_FPS` caps it), running while the app takes a frame at each callback and paused at the first callback nobody waits for; its callback stops the run loop so the wait ends at once; an `NSProcessInfo` activity while frames run; a timer before macOS 14 | the link's target time |
| headless | a virtual clock that tests move (`Platform::advance_clock`) | exact |
| any | `RF_FRAME_CLOCK=timer`: a timer at the refresh rate; a display that says nothing for 250 ms (a hidden window) gives slow frames | one interval ahead |

**Prediction.** Where frames are reported, the clock learns how long a
frame takes from the display's frame to the screen (a moving average) and
predicts the first display frame that far ahead. Measured on Wayland
(Hyprland, 240 Hz): 99.5% of the frames are shown in the predicted display
frame.

**Late starts.** A frame started the moment the display takes its last one
waits most of a display frame in the compositor. So the clock starts each
frame a little later than the one before, until one comes late twice at
about the same place; from then on it starts frames as late as the
hand-over stays clear of that limit (by a margin of an eighth of the
interval, at least 1 ms, and by the app's largest recent work with a
quarter more). The frame's time stays the same; its input is newer. Only
where shown frames are reported (Wayland today).

**Latency rules.** Input, then update, then record: `FrameClock::begin` is
called after the events of the loop turn, and it is false while a frame is
on its way, so input that comes meanwhile is in the next frame, which is
made when the display asks. Present modes (`PresentMode`,
`RF_PRESENT_MODE`): vsync by default (FIFO; Direct3D 12 sync interval 1),
so a window never shows more frames than its display, also where the frame
clock gets no frame events; `low-latency` (Vulkan mailbox, else relaxed
FIFO, else FIFO; Direct3D 12 sync interval 0 on a flip swapchain with a
frame latency of 1) and `immediate` for tool windows. Two
frames in flight at most (`FRAMES_IN_FLIGHT`). No wait without a limit on
the UI thread: `vkAcquireNextImageKHR` gives up after 100 ms (the frame is
left out and drawn again), and Direct3D 12 waits in the event loop, not in
`Present`.

**Numbers** (Wayland, Hyprland, 240 Hz, Radeon 8060S; input at uneven
times while an animation runs; median and 95th percentile of the time from
the input to the display's report of the frame that shows it):

| | before (8 ms timer, FIFO) | frame clock | frame clock, render thread |
|---|---|---|---|
| Vulkan, light frame | 23.1 / 25.1 ms | 7.5 / 9.4 ms | 7.5 / 9.5 ms |
| Vulkan, 1500 boxes change | 23.1 / 24.8 ms | 9.2 / 11.2 ms | 9.2 / 11.3 ms |
| CPU renderer, light frame | 6.2 / 8.2 ms | 7.2 to 7.9 / 9.3 to 9.9 ms | 8.2 / 9.8 ms |
| CPU renderer, 1500 boxes change | 7.4 / 8.5 ms | 10.0 / 12.0 ms | 10.0 / 11.8 ms |
| first frame after a pause (both) | 4.2 ms | 4.0 ms | 4.0 ms |

The Vulkan loop was three display frames behind (the FIFO queue was always
full); now it is under two. The old CPU loop drew at once on every input,
also twice in one display frame (6% more frames, some never shown); it was
1 to 2.5 ms faster for that. Before the late starts the clock's numbers
were 10.7 ms on both renderers.

**The render thread** (`AppOptions::render_thread`, `RF_RENDER_THREAD=1`,
off by default). The UI thread makes the display list and hands one owned
`FramePacket` to the render thread: the list (a copy of the commands; the
heavy data is behind `Arc`s), the fonts (one clone while they do not
change), the size and the render-target calls. No lock on the frame's
path: packets and answers go through channels. The UI thread may be one
frame ahead (`Renderer::busy`); the CPU renderer's surface travels with
the packet, so there it is one frame at a time, and the pixels are shown
by the UI thread when they come back. Render targets and custom renderers
run on the render thread (`Renderer::targets` queues the calls; a custom
renderer gets the backend's pass and what it captured, nothing of the UI
thread). Tools shown over the app are in the same list, so their GPU time
is not timed apart there. On the headless backend the packets run on the
calling thread: the same pixels as the direct way (a test compares them,
and a second test runs a real thread). It stays off by default: with a
GPU frame of about 1 ms on the UI thread it changes neither the latency
nor the frame rate here. It is for apps whose renderer part is large.

### 4.2 The CPU renderer: frames that cost what changed

`rf-render/src/fatmap.rs`, `fatmap_text.rs`, `damage.rs`. Bench:
`cargo run --release -p renderfi --example cpu_bench`.

- **Damage** (`rf_render::DamageTracker`). Each frame, one walk over the
  display list makes a small record per drawing command: a 128 bit hash of
  all that decides its pixels (the command, the clips and transforms
  around it, the offset of a nested list) and the box of device pixels it
  can touch. The records of two frames are matched in order; the boxes of
  the records without a partner, merged into at most 8 boxes that do not
  overlap, are the damage. A pixel outside them is touched by the same
  commands in the same order in both frames, so it is the same.
  When more than 60% of the target is damaged, the frame is drawn in full.
- **Drawing the damage** (`FatmapRenderer::render_changes`). fatmap cuts a
  shape at the clip before it computes coverage, so a round rectangle
  under a smaller clip can differ in the last bit (the random test shows
  it at once). So a changed box is not drawn with a clip. It is drawn
  with fatmap's scissor (`fm2d_set_scissor`, fatmap 0.13): the commands
  that can touch the box are drawn into the window's surface with the
  same clips as in a full frame, and fatmap writes only the pixels of the
  box. Those pixels are, bit for bit, the ones of a full frame. fatmap
  skips the rows, the strips and the parts of clip masks outside the box.
  A box under 256x256 pixels is drawn on the calling thread: waking the
  pool costs more.
- **Backdrop filters.** A `Cmd::Backdrop` reads the pixels drawn before
  it under its box (the edges repeat), and nothing else. So a frame with
  one is still drawn in part, with one more rule: a box of damage that
  touches the box of a backdrop takes all of it in, until nothing changes
  (a backdrop can sit over a backdrop). A backdrop that no damage touches
  is not run again. On the GPU a backdrop with a cache key (the node)
  keeps its two pool textures, the copy of what is behind it and the
  filtered picture. The builder runs a `DamageTracker` over the display
  list, only in frames after one with such a backdrop, and asks it: did
  anything that is drawn before the backdrop and can touch its box change
  (`backdrop_changed`)? If not, and the filter, the pixels of the box and
  the scale are the same, the frame cuts no pass, copies nothing and runs
  no blur pass: one instance draws from the kept textures. A render
  target counts as changed in every frame. A backdrop inside a layer or
  a 3D transform is not kept.
- **Exact by test.** `rf-render/src/damage_tests.rs`: random scenes of
  every kind of command that change from frame to frame, drawn in part
  and in full, at five scales, on one thread and on all: every pixel is
  equal (24,000 frames in the long run). `rf-widgets/tests/damage.rs`
  does the same with the skin gallery and random input.
- **Clips that change nothing are left out.** For fatmap a clip that is
  not a whole-pixel rectangle is a mask as large as the clip (inside the
  box that is drawn), cleared for each clip; fatmap keeps the masks for
  the next frame (`RF_CPU_CACHE_MB`, 96 MB by default). A clip goes to
  the canvas only when a command needs it: a command whose box is well
  inside the clip gets the same pixels without it. A rectangle or a
  picture that covers a round clip fills the clip's shape instead (the
  same coverage, no mask). The modeler has 34 round clips; 7 still need a
  mask. This was most of a full frame.
- **What is kept between frames.** The fatmap canvas (the command list,
  the rasterizer and buffers of each worker thread), the images of text
  lines by what they show and where (128 MB at most; a frame with the
  same text blends nothing), shadow images (64 MB at most, the least
  recently used go first), paths and app images. A frame like the last
  one allocates nothing on the fatmap side.
- **The window gets only the boxes** (`Window::present_damaged`):
  Wayland `wl_surface.damage_buffer` (each shm buffer is brought up to
  date with the boxes it is behind), X11 one `XPutImage` per box, Windows
  one `SetDIBitsToDevice` per box. macOS still shows the whole frame.
  `Renderer::damage` gives the boxes. The GPU backends have their own
  damage, made from the instances (4.4).
- **Zones** (rf-trace): `cpu.render` and inside it `cpu.damage` (the
  walk and the diff), `cpu.record` (commands to fatmap), `cpu.flush`
  (fatmap draws, on all threads), `cpu.text`, `cpu.shadow`,
  `cpu.image`; `cpu.present` is the copy to the window. fatmap records
  first and draws later, so there is no zone per kind of command; the
  bench draws each kind alone instead.
- `RF_SHOW_DAMAGE=1` tints what is drawn again. `RF_PLATFORM_LOG=1`
  prints fatmap's SIMD level and the CPU cores.

Render time on Linux (32 threads, AVX-512), modeler, median of the frames
that changed. "Before" is every frame in full with every clip as a mask.
"fatmap 0.12" is the damage code with masks of the size of the window and
a second surface for changed boxes.

| | 1920x1080 scale 1 | 2560x1440 scale 1.5 | 3840x2160 scale 2 |
|---|---|---|---|
| full frame, before | 4.8 ms | 19.8 ms | 34.4 ms |
| full frame, fatmap 0.12 | 2.6 ms | 10.5 ms | 13.5 ms |
| full frame | 1.1 ms | 1.4 ms | 2.2 ms |
| hover | 0.04 ms | 0.04 ms | 0.05 ms |
| click | 0.03 ms | 0.03 ms | 0.03 ms |
| animation (a transition) | 0.06 ms | 0.06 ms | 0.09 ms |
| slider drag (a fifth of the window changes), fatmap 0.12 | 6.8 ms | 12.8 ms | 19.9 ms |
| slider drag | 0.6 ms | 0.8 ms | 1 to 2 ms |

The skin gallery: a full frame 1.1, 1.1 and 1.3 ms; hover, click, slider
drag and animation 0.02 to 0.08 ms at all three sizes.

Page faults per frame (the bench prints them) are 0 for a hover, a click
and an animation and under 20 for the slider drag, also with a heap that
gives freed memory back to the system as the Windows heap does (glibc
with `MALLOC_MMAP_THRESHOLD_=131072 MALLOC_TRIM_THRESHOLD_=131072`; with
fatmap 0.12 the slider drag had 11,000 to 17,000). fatmap 0.13 makes a
clip mask as large as the clip, keeps masks and buffers for the next
frame and has the scissor that draws a changed box in place.

### 4.4 The GPU renderers: frames that cost what changed

A GPU frame used to be built, written and drawn in full for every change:
all instances made again, all of them written to the GPU's buffers, every
pixel of the window shaded again. Now the cost follows the change, in
three steps. Each step gives the same frame, or the same pixels, as a
frame made in full. Code: `rf-render/src/gpu/keep.rs` (the builder) and
`gpu/renderer.rs` (the frame code of every GPU backend).

- **Kept instances.** The display list is made of kept pieces (2.5.1,
  point 4): a nested list stays the same list while nothing in it
  changes. The builder keeps what a piece made (instances, clip entries,
  batches) together with the state the piece was walked in: the clip and
  the transform around it, the offset, the scale, the batch it adds to.
  While the list and that state are the same, the kept bytes are copied
  in place of a new walk. The builder fills two lists in turns, so a
  piece that was at the same place two frames ago is not even copied.
  The frame is equal, to the byte, to the frame of a full walk. A piece
  is not kept when its walk depends on more than that state: an effect
  layer, a backdrop, a 3D transform, a render target, a sprite that lives
  for one frame. When the atlas gives up regions, nothing kept holds.
  The kept bytes of all pieces have a budget (48 MB); past it all are
  dropped and come again as needed.
- **Changed bytes.** The builder says which instances and clip entries
  differ from the frame before (`Builder::changed`). The buffers of a
  frame slot stay as the slot's last frame wrote them; a frame writes
  only the range that changed since (`Device::write_frame_part`).
- **Damage.** The builder says which pixels can differ from the frame
  before (`Builder::damage`). The instances of the two frames are matched
  in order: a piece that was copied matches itself, the instances between
  are compared one by one (the instance, its clip entry, the numbers of a
  styled box, the pipeline its batch is drawn with). A pixel outside the
  box of every instance that is not matched is touched by the same
  instances in both frames, in the same order, so it keeps its color. A
  window image (or the offscreen image) keeps the picture of the last
  frame drawn into it, and a frame draws only the damage: the render pass
  keeps the image; for each box of damage the box is cleared and the
  batches that can touch it are drawn with the scissor at the box
  (`Batch::bounds` says which). A swapchain has several images, each with
  the picture of another frame: each one gets the damage of all frames
  since it was drawn. The damage of a frame also goes to the window
  system, which then composes less (Vulkan:
  `VK_KHR_incremental_present`).
- **When everything is drawn.** The first frame; a new size, scale or
  clear color; a frame with effect layers, a 3D transform or a sprite
  that lives for one frame (now or in the frame before); after the atlas
  gave up regions; after a frame for another surface (a render target);
  when more than 60% of the target is damaged. An instance that shows a
  render target counts as changed in every frame.
- **Which backends.** The kept instances and the changed bytes are in the
  shared builder: every GPU backend has them. Writing a part of the
  buffers and drawing only the damage need three calls of the device
  (`write_frame_part`, `retained`, `begin_part`, with defaults that write
  and draw everything). Vulkan has them. Direct3D 12, Metal and WebGPU
  still write and draw every frame in full.
- **The pictures of window images.** Vulkan does not promise that a
  swapchain image keeps its pixels after it was shown. The window systems
  keep them, and other toolkits rely on that too. The rf-vulkan example
  `retain_window` checks it on the machine it runs on: it shows frames in
  a window that closes by itself, reads each window image back and
  compares it with the frame drawn in full. `RF_GPU_RETAIN=0` (or
  `GpuRenderer::set_keep(false)`) turns all of this off.
- **Kept layer pictures have a budget.** A layer with a cache key
  (`will-change`, a fade, a filter) keeps its textures from frame to
  frame. All kept pictures together stay under
  `BuilderOptions::layer_budget` (256 MB by default, four bytes a pixel).
  A new picture that does not fit takes the room of the ones shown least
  recently, never of one that the frame being built has used. A picture
  larger than the budget is not kept: its layer is drawn in every frame.
  `BuildStats::layer_bytes` says how much is kept.
- **What is not done: region layers.** A dock area, a panel or a scroll
  container does not get a texture of its own. With the damage, a part of
  the window that did not change is not drawn again, which is what such a
  layer is for, and it costs no memory: the window image is the kept
  picture. What a texture per region would add is scrolling and moving
  without drawing the content again. That is not the same picture in
  every case: content drawn into a texture and put over what is behind
  it blends in other steps than content drawn in place, text in it has no
  LCD smoothing, and a shape at another place on the pixel grid gets
  other edge pixels. So it was left out: every shortcut here must give
  the same pixels. A scrolled list is built and drawn again inside its
  box only.
- **Long lists.** A node with 256 children or more keeps the ink bounds
  of its children in groups of 32 (`InkGroups` in `renderfi/src/frame.rs`).
  The display list and the hit test look at a group at a time, so the
  rows of a long list that are out of view cost one test for 32 rows.
- **Exact by test.** `rf-render/src/gpu/keep_tests.rs`: random pieces
  with random changes, a builder that keeps against one that keeps
  nothing: the same instances, clip entries and batches, the changed
  ranges hold every changed byte, the damage holds every pixel that is
  drawn in another way. `renderfi/src/kept_tests.rs` does the same
  comparison of the two builders for every list of its random UI.
  `rf-render/tests/gpu/retain.rs` (run by rf-vulkan): a UI with random
  changes drawn by a renderer that keeps and by one that draws in full:
  the same pixels (19,200 frames over 8 seeds in the long run).
  `renderfi/tests/hover_budget.rs` fails when a hover frame costs more
  than its budget: nodes styled, instances made again, bytes changed,
  pixels drawn again (the time: an ignored test, `--ignored`).

Numbers are in `docs/perf-log.md`, section 6.

### 4.0.1 The modeler app

`apps/modeler` is a small 3D modeler written as app code on the public
API. It is the proof that the framework needs no "3D viewport widget":
the parts are enough. The guide walks through it
(`docs/guide/custom-widgets-modeler.md`).

- **In the framework** (general, nothing knows a modeler): render targets
  and `Scene3d` with its draw styles on every backend and on the CPU;
  `Camera` (project, unproject, ray, world units per pixel) and
  `Anchor3d`; native widgets with the `Painter`, pointer capture and
  actions; pointer lock in rf-platform; reading target pixels back; the
  undo stack (rf-app-kit), the timeline, the tree view, the property grid
  and the asset loader.
- **In the app**: the mesh crate (`apps/modeler/crates/mesh`: polygon
  mesh, edit tools, BVH, picking, scene, OBJ and glTF; it does not use
  renderfi), the document (`doc.rs`), the `<viewport-3d>` native widget
  (`viewport.rs`), the camera (`nav.rs`), the shading modes as draws
  (`shading.rs`), the gizmo (`gizmo.rs`, written to be reused: it needs a
  camera, a frame and a painter), the panels, files and keyframes.
- **One widget per view.** The widget says what to draw (`take_scene`)
  and the app fills a render target or CPU pixels (`views.rs`), only for
  a view whose document revision, camera, size or mode changed. Overlays
  (gizmo, rubber band, axis widget, pie menu) are painted in screen space
  over the picture: a change is a repaint of one widget and never a
  layout.
- **Undo by snapshot.** `State` (scene, mode, selection) is cheap to
  clone, because meshes and textures sit behind `Arc`. An edit is
  `begin_edit`, changes, then `commit` (one `Step` with the state before
  and after, into the document's outbox) or `cancel`. The app records
  each step as a `DocStep` command of the one `UndoStack` that also holds
  timeline edits and widget values. A drag is one step. A step costs the
  meshes the two states do not share. We chose snapshots over one command
  type per tool: a new tool needs no undo code, and a wrong undo is not
  possible.
- **Draw caches.** The document keeps the draw data of each object
  (triangles, edge lines, the outline mesh, the BVH, the id mesh of the
  faces) and makes it again only when that object's mesh changed (the key
  is the mesh pointer, a counter and the normals mode). The edit mode
  overlays are made again when the selection changed. A camera move or an
  object move makes nothing new. The BVH is built at the first pick after
  a change.
- **Picking.** Clicks, box and lasso use the CPU (a ray against the BVH;
  vertices and edges by distance on screen): the answer is needed at
  once. The hover highlight reads one pixel of an id picture on the GPU
  when the backend can read targets back (Vulkan), one frame late, and
  falls back to the ray cast elsewhere.
- **The document is `Arc<Mutex<Doc>>`**, because a native widget must be
  `Send`. The lock is never contended. The rule: never hold it across a
  call that runs widget code (`input`, `update`, rendering,
  `with_native`).
- **Keys** go to the view under the pointer, not to the focused node: the
  app routes them with `with_native` before it gives them to the UI.

Measured numbers (the test `numbers` in `apps/modeler/src/tests.rs`):

**Measured** (release build, Radeon 8060S with RADV, Vulkan, a 1600 x 1000 window, the test `numbers` in apps/modeler/src/tests.rs: `cargo test --release -p modeler numbers -- --ignored --nocapture`; a frame is everything from the scene of the view to the GPU being done with the whole window):

| What | Time |
|---|---|
| Orbit around a mesh of 100 480 triangles, solid | 0.73 ms per frame (about 1350 frames per second) |
| The same in material, wireframe (100k edges as lines), x-ray | 0.67 ms, 0.63 ms, 0.68 ms |
| Orbit in edit mode: 50 242 vertex dots and every edge as a line (one draw call each) | 0.66 ms per frame |
| Drag the gizmo of that object: all four views draw again | 1.69 ms per frame; 0 nodes are laid out again |
| Pick an object (a ray against the BVH) | 0.35 us |
| Pick a face, an edge, a vertex of the 100k mesh on the CPU | 0.3 us, 198 us, 225 us |
| Build the BVH of the 100k mesh (once per mesh change, at the first pick) | 26 ms |
| Hover pick on the GPU: an id picture, one pixel read back | the answer is there 0.5 ms after the request, with the next frame; nothing waits |

A drag of vertices in edit mode makes the mesh's draw data again in every frame (triangles, edge lines, dots). This is not measured here and is the cost to cut next (`TriBuffers::update_positions` in the mesh crate is there for it).

### 4.1 fatmap API v2 (planned)

fatmap's engine (span rasterizer, fused pipeline, strip and tile parallelism,
SPIR-V ahead-of-time compilation) stays. Its public API is replaced with a
Vulkan-style one, borrowing the conventions but not the full model:

- `FmDevice` (SIMD level, executor, allocator callbacks, debug callback);
  no process-wide global state.
- `FmImage` (more formats: RGBA8/BGRA8, sRGB, RGBA16F, R8, A8, depth; updated
  by copy commands, which glyph atlases need), `FmBuffer`, `FmSampler`.
- `FmPipeline`: immutable SPIR-V or ahead-of-time program plus raster, depth and
  blend state.
- `FmPath` (pre-flattened, cached) and `FmPaint`.
- `FmCommandList` is always recorded, with no immediate/deferred split. It mixes
  3D draws, 2D path fills, `fmCmdDrawRoundRects` (batched UI rectangles),
  `fmCmdDrawGlyphs`, layers (opacity, clip, blur, filters) and copies.
- `FmQueue` with asynchronous submit and fences; `FmSwapchain` presentation
  extensions per OS.
- The canvas API (`fm2d`) becomes a thin layer on top; fatgl moves to the new API.

Before committing to the batched UI path, benchmark a mock modeler frame at 4K
(see §8).

## 5. Text

`rf-text` has zero dependencies:

- OpenType/TrueType parsing: cmap, metrics, glyf and CFF outlines, GPOS and
  `kern` kerning, GPOS mark positioning (mark to base, to ligature and to
  mark), GSUB ligatures, glyph composition (`ccmp`) and the Arabic joining
  forms, collections, and the colour glyph tables (§5.2);
- grapheme clusters (UAX #29, `grapheme.rs`, tables generated by
  `scripts/gen_grapheme.py` and checked against the Unicode test file): a
  cluster is one unit for shaping, carets, hit testing and line breaking;
- rich text spans, font fallback (the app's chain, then system fonts, §5.3),
  simplified UAX #14 line breaking, alignment, hit testing and caret positions;
- right-to-left and mixed text (§5.4): the Unicode bidirectional algorithm
  (UAX #9, `bidi.rs`), Arabic joining, mirrored brackets, carets, hit
  testing and selections in visual order;
- inline boxes (`layout_inline`): room for boxes that flow in the text;
- `TextBlock`: one layout per paragraph, stacked, with carets, hit testing,
  visual lines and the paragraphs in a band (text fields use it so an edit
  lays out one paragraph and painting skips what is out of view).

Gaps: contextual GSUB and GPOS lookups, multiple substitution that gives
more than one glyph, cursive attachment (§5.4 says what that means for
Arabic fonts).

**Text is shaped once** (2026-11-29). A layout has two parts. Shaping
chooses the glyphs, joins them (ligatures, marks, right-to-left runs) and
kerns them: the costly part, and no width is in it. Line breaking puts
the shaped items on lines for a wrap width and aligns the lines.
`rf_text::shape` gives the first part as a `ShapedText`;
`ShapedText::layout` makes the lines from it, as often as wanted, and
gives the very layout that one call of `layout_inline_features` gives
(`tests/shaped.rs`: random text, spans, boxes and options, compared bit
for bit). `TextLayout::aligned` moves one line that is not wrapped to its
place in a width, with the code that aligns the lines of a layout.

The text cache of a `Ui` (`TextCache` in `renderfi/src/frame.rs`) uses
them so that only text with new characters, a new font or a new size is
shaped:

| What is asked | What the cache does |
|---|---|
| One line where it starts (a label, any text that is measured) | One layout, shaped once |
| The same line aligned in a box (centered, right, right-to-left) | The layout above, moved: for every width of the box |
| Text that wraps, or has more lines to align | Its shaped form is kept; the lines for each width are broken from it. Text of 64 bytes and more that may wrap keeps its shaped form from its first layout on |
| A line cut with `text-overflow: ellipsis` | Kept by the width it was cut to |
| `text-wrap: balance` (up to ten layouts for one text) | One shaping, then lines only |

The keys are the full content: the text and style of each piece, the
boxes in the text, the direction and the rules, and for a layout the two
widths. So nothing is ever invalidated: a change is another key. The
cache has a byte budget (8 MB for each of two generations: what is used
moves to the young one, and the old one is dropped when the young one is
full). `Ui::text_stats` gives its entries and bytes and counts the texts
shaped, the layouts made from shaped text, the layouts taken as they are
and the entries dropped; `FrameStats::shaped` is the number of texts
shaped in an update. `cache_tests.rs` asks random texts for random widths
in a random order, with a small budget too, and compares each layout with
one made from nothing.

Arabic and Hebrew are shaped by our own code (§5.4). Scripts that need
reordering and conjuncts (Indic) may use `harfrust` behind an optional
`complex-shaping` feature. Unicode tables are generated offline from the
Unicode data files and checked in (`scripts/gen_grapheme.py`,
`scripts/gen_bidi.py`). Fonts are parsed and laid out in Rust; fatmap only
rasterizes outlines.

### 5.1 How glyphs are drawn

Goal: small text (11 to 13 px at scale 1 to 1.75) as crisp as the system's.

- **Light hinting** (`rf-text/src/hint.rs`). Like FreeType's "light" mode:
  only `y` moves, so widths, advances and layout do not change. Per font,
  once: the shared heights (baseline, x-height, cap height, ascender,
  descender and their overshoots) are measured from the outlines. Per glyph
  and device size: the flat parts of the outline are grouped into edges and
  horizontal stems; edges in a zone go to the zone's pixel row, stems get a
  whole number of pixels (at least one), and all other points are
  interpolated. Line baselines are rounded to whole device pixels, so a line
  shares one grid.
- **Placing** (`GlyphRun::place`), as Chrome and Skia do for upright text:
  the baseline is rounded to a whole device pixel row after the scale and
  any transform that only moves or scales (`TextRender::snap`), hinted or
  not; `x` keeps 4 steps per pixel. Not snapped: text in a layout animation
  (its boxes are not snapped either, so the text moves with them on quarter
  pixels) and text read through a transform that turns or animates.
- **One place for glyph pixels** (`rf-render/src/glyph.rs`), used by the CPU
  and the GPU backends, so they agree to a level or two. The cache key holds
  font, glyph, device size, position within the pixel (4 steps on x) and the
  mode (hinting, smoothing, stem widening).
- **Smoothing**: gray; LCD (3 samples per pixel across the stripes, FreeType's
  5-tap filter, RGB / BGR / vertical orders); or on/off pixels.
- **LCD blending** needs one coverage per color channel. Vulkan uses
  dual-source blending (`dualSrcBlend`): the fragment shader's second output
  is what each channel of the target loses. All other shapes output their
  alpha there, so one pipeline and one draw call still draw everything.
  fatmap does the same with a multiply and an add. LCD text falls back to
  gray when the GPU lacks the feature, when the target or the text is not
  opaque, when the stripe order is unknown, and (for `auto`) at scale 2 and up.
  Inside a transform that only moves (and does not animate) text keeps its
  exact pixel positions and stays LCD; inside one that turns, scales or
  animates it is gray.
- **Contrast**: blending is done on encoded colors (§4), as in Chrome. The
  coverage is corrected for the text color as Skia does it in Chrome on
  Linux (`SkMaskGamma` with `SK_GAMMA_EXPONENT` 1.2 and `SK_GAMMA_CONTRAST`
  0.2; the luminance kept to 3 bits): light text gets a power below 1
  (white: 1/1.2), dark text stays as it is. No stems are widened (Skia on
  Linux widens none). Measured against headless Chromium on Linux (Noto
  Sans, 11 to 24 px, regular and bold, 1x and 2x): the ink of light and of
  dark text is within 1% of Chrome's in total. `Ui::set_text_contrast`
  (0 to 1, default 1) scales the correction; 0 is the plain coverage.
- **Line boxes** (`rf_text` `line_metrics`), as Blink places the
  baseline: the ascent and the descent are rounded to whole pixels
  (SimpleFontData), and of the leading (the line height minus both) the
  part above the text is half, rounded down to a whole pixel
  (`CalculateLeadingSpace`); the rest goes below. The baseline is a whole
  number of pixels under the top of its line, on the same row as in
  Chrome (90 of 90 cases, 10 to 24 px, six line heights).
- **x-height**: as FreeType's light hinting (`af_latin_metrics_scale_dim`),
  the top of round small letters plus 40/64 pixel is cut to a row, and all
  heights are fitted at the vertical scale that puts it there
  (`hint::vertical_scale`). So the x-height goes up already from 3/8 of a
  pixel over a row: 12 px Noto Sans (6.4 rows) has an x-height of 7 rows,
  as in Chrome on Linux. Widths do not change.
- **CSS** (inherited, so `:root` sets app defaults and a theme can override):
  `font-smooth: auto | subpixel | grayscale | none` and `text-rendering: auto |
  optimizeLegibility | geometricPrecision | optimizeSpeed`
  (`geometricPrecision` turns hinting off for zoomed text; its baseline
  is still snapped).
- **The screen**: `Ui::set_subpixel_order` (C: `rfSetSubpixelOrder`). The
  platform layer reports it (`Window::subpixel`: Wayland `wl_output` geometry,
  X11 `Xft.rgba`, or `RF_SUBPIXEL`). It is per window: each window has its
  own `Ui` and can be on another screen. `rf_app::follow_screen` passes it
  on before every frame (`AppWindow::draw` and `Renderer::draw` call it),
  and a window moved to a screen with other stripes draws again.
- **Other scripts.** Zones are heights, so every glyph of a font with Latin
  letters uses them (Cyrillic and Greek sit on the Latin rows). A font
  without Latin is measured from its Cyrillic or Greek letters. CJK
  ideographs have no x-height: the bottom and the top of the box they fill
  are two more zones (`Zones::ideographic`, `ideographic_top`), measured
  from a few ideographs with a bar at the edge of the box.

Gaps: no TrueType bytecode and no horizontal hinting; scripts other than
Latin, Cyrillic, Greek and CJK get stem fitting but no shared heights (the
`BASE` table is not read).

### 5.2 Colour glyphs (emoji)

- **Kinds** (`rf_text::GlyphKind`): layers (`COLR` version 0 and 1 with
  `CPAL`: solid colours, linear, radial and sweep gradients, transforms,
  glyph clips, layers with composite modes; variable paints use their
  default), pictures (`CBDT`/`CBLC` and `sbix`, PNG) and SVG documents.
  rf-text only finds and walks the data (`Font::paint_color_glyph` calls a
  `ColorPainter`, `bitmap_glyph` returns the PNG of the nearest strike), so
  it still has no dependencies.
- **A glyph says how it is drawn.** `FontId` carries flags next to the font
  number: `COLOR` (a colour glyph), `BOLD` and `OBLIQUE` (a face made by
  drawing), `SYSTEM` (a font of the system). They travel with every glyph in
  layouts and display lists, so renderers need no extra data and plain text
  pays one predictable branch.
- **Pixels** (`rf-render/src/color_glyph.rs`), one function for both
  backends: fatmap fills the layers (the innermost glyph clip is the shape,
  a brush keeps its own transform; a composite is a layer surface drawn with
  the blend mode; a sweep is fatmap's conic gradient), pictures are decoded
  by rf-image and scaled (the mean of the area when made smaller), SVG
  glyphs go through rf-svg. Colour glyphs sit on whole pixels and are never
  hinted or LCD-filtered. The key is font, glyph, device size and the text
  colour (only its alpha when the font cannot use the text colour: palette
  entry 0xFFFF, `currentColor`).
- **GPU**: a `KIND_COLOR` sprite in the colour pages of the atlas, cached
  like other glyphs. No shader change. **CPU**: the same pixels are blended
  into the line image of the text run. Inside a transform that turns or
  scales, both draw the upright pixels through the transform.
- **Emoji sequences** are the font's own GSUB ligatures (`ccmp`). A cluster
  that shows as emoji (emoji presentation, or `U+FE0F`) takes all its glyphs
  from one colour font; variation selectors and joiners are never drawn and
  a ligature may skip them (as HarfBuzz does).

### 5.3 System fonts and fallback

- **Opt-in** (`Ui::enable_system_fonts`, `FontCollection::enable_system_fonts`),
  so tests, goldens and UIs that want the same look everywhere are not
  touched. The bundled fonts stay the base.
- **The index** (`rf_text::system`): the font folders are scanned without
  libfontconfig (`/usr/share/fonts`, `/usr/local/share/fonts`,
  `~/.local/share/fonts`, `~/.fonts`, plus `<dir>` entries of fontconfig's
  files). Per face: family, weight, width, italic, monospace, colour, and
  the cmap coverage as ranges. A cache file
  (`$XDG_CACHE_HOME/renderfi/fonts-v2.bin`) keyed by path, size and mtime
  makes the next start a directory walk. The OS parts are in `system/os.rs`
  (Windows and macOS list their font folders; DirectWrite and CoreText are
  TODO).
- **Lazy**: the index is read when a character is first missing or a family
  is first asked for by name; a font file is memory-mapped and parsed when
  one of its glyphs is first used (`FontBytes::open`, raw `mmap`).
- **Fallback** per character: the app's chain, then the best installed face
  by a fixed ranking (colour faces for emoji; no icon or last-resort fonts;
  the family class of the primary font: mono, serif, sans; the regional CJK
  variant of the locale; normal width; weight; italic). Picks are remembered.
  A fallback font never changes the height of a line.
- **Families** (`font-family`): a list; `sans`/`mono` (and `sans-serif`,
  `monospace`) are the bundled fonts, other names are added fonts, installed
  families or CSS generic families.
- **Bold and italic**: a real face of the family (added, else installed),
  else made by drawing: the outline is widened all around by 1/28 em, or
  slanted by 0.2. Advances do not change, so a terminal grid holds.

Bundled fonts: Noto Sans, Noto Sans Bold and Noto Sans Mono (OFL 1.1,
`assets/fonts/OFL.txt`), behind the `default-fonts` feature. `rf-math`
has its own: Latin Modern Math (§5.5). The small emoji
fonts under `crates/rf-text/tests/fonts` are test data only
(`scripts/make_test_emoji_fonts.py`), and so are the Arabic and Hebrew
subsets there (`scripts/make_test_bidi_fonts.py`, OFL 1.1).

### 5.4 Right-to-left and bidirectional text

Text stays in the order it is typed (logical order) everywhere: in the
node, in the text buffer, in offsets of carets and selections, in the
accessibility text interface. Only a laid-out line is in visual order.

- **The fast path.** One scan (`bidi::has_rtl`) looks for a character that
  can make text run right to left: R, AL, AN and the right-to-left
  controls. All of them are from U+0590 on, so the scan is a pass over
  the bytes for a value of 0xD6 or more (64 bytes at a time, SIMD), and
  only text with such bytes is looked at character by character. Text
  without one, in a left-to-right paragraph, has only even levels: it is
  laid out exactly as before, and the layout has no runs. The code for
  mixed text is kept out of line (`#[cold]`).
- **Levels** (`bidi.rs`, no dependencies): rules P2 to I2 of UAX #9 with
  isolates and bracket pairs, on one class byte per character
  (`scripts/gen_bidi.py` makes the two-stage table, the mirror pairs and
  the bracket pairs, 39 KB). Characters that rule X9 removes stay in the
  text (UAX #9 section 5.2). `BidiTest.txt` (770,241 cases) and
  `BidiCharacterTest.txt` (91,707 cases) pass in full (`tests/bidi.rs`).
  The two files are 15 MB, so they are not in the repository:
  `scripts/fetch_unicode_tests.sh` fetches them into `third_party/unicode/`
  and checks their SHA-256. Without them the full tests are skipped; a
  sample of about 300 lines in `tests/data` always runs.
- **Shaping** happens in logical order, before lines are broken:
  - a bracket at an odd level takes the glyph of its mirror character (L4);
  - Arabic letters get a joining form from their neighbours (the joining
    types of `ArabicShaping.txt`; marks and format characters are
    transparent; U+200C and U+200D work), and the font's `isol`, `init`,
    `medi` or `fina` lookup is applied to that one glyph;
  - the ligature features then make lam-alef (`rlig`) from the forms. A
    ligature keeps one caret place per character, as for "fi";
  - marks are placed by the font's anchors (GPOS `mark` and `mkmk`): mark
    to base, mark to a part of a ligature, mark to mark. This is used for
    all scripts, so Latin combining accents are placed by the font too.
- **Fonts.** The Arabic font must give its forms as single substitutions
  and lam-alef as a ligature, like Noto Sans Arabic UI. Fonts that first
  split a letter into a body and its dots (`ccmp` with multiple
  substitution, then contextual lookups: the newer Noto Sans Arabic, Noto
  Naskh Arabic, Noto Kufi Arabic) are not shaped right: their letters are
  in the right order but most stay unjoined. Nastaliq fonts need cursive
  attachment and are not supported. The system font fallback does not know
  this yet, so an app for Arabic should add a font that works. Kerning of
  Arabic fonts that is in the `arab` script only is not read. A lam-alef
  with a mark between the two letters is not joined into the ligature.
- **Lines** are broken in logical order. Then each line is ordered: L1
  (white space at the line end goes to the paragraph level) and L2 (runs
  are turned around from the highest level down). `TextLayout::runs` lists
  the runs of every line from left to right. In a right-to-left run the
  glyphs are stored from left to right too, a ligature is drawn from its
  last character, and the first glyph of a caret unit is at the unit's
  left edge. White space at the end of a line hangs out of it on the end
  side (left of x = 0 in a right-to-left paragraph).
- **Paragraph direction** comes from `LayoutOptions::direction` (CSS
  `direction`; `Auto` for `unicode-bidi: plaintext` takes the first strong
  character of each paragraph). `bidi_override` is `unicode-bidi:
  bidi-override`. `embed` and `isolate` are the same as `normal`: a text
  node is a block of its own, and spans cannot set a direction.
  `text-align: start` and `end` follow the direction of each paragraph.
- **Carets.** `caret(offset)` is the leading edge of the character at the
  offset: its right edge in a right-to-left run. Where two runs meet, one
  offset has two places; the one next to the run with the lower level is
  taken (where text of the paragraph's direction goes on). There is one
  caret, not two. `hit_test` gives the offset whose caret is drawn at the
  edge nearest to the point, so a click always shows the caret where it
  was made. `line_range` gives the pieces of a line that a byte range
  covers: one per run. Caret movement with Left and Right is logical.
- **Widgets** mirror by the layout (§2.5) plus a block of `[dir=rtl]`
  rules in the widget style sheet for sides that differ (paddings, the
  toggle knob, the slider fill) and a few lines of code: popups line up
  with the right edge of their anchor, a slider counts from the right and
  swaps its arrow keys, scroll bars are at the left. `tree::is_rtl` is the
  one question a widget asks.

Cost, measured (best of 12 runs each, before and after, `cargo test
--release -p rf-text --test layout -- --ignored perf`): layout of 10,000
Latin characters 188 µs and 187 µs; the same with many ligatures 257 µs and
260 µs; a 50-character paragraph 3.17 µs and 3.17 µs. The terminal and
textarea benches (`apps/vterm/examples/vterm_bench.rs`,
`crates/renderfi/examples/notes.rs`) show the same UI times before and
after, within the spread of the runs.

Not handled: a direction on a span inside a text node (use control
characters or separate nodes), visual caret movement, two carets at a
direction change, `direction` from the language file, horizontal scrolling
that starts at the right, mirroring of canvases and of the timeline.

### 5.5 Math (`rf-math`)

Formulas are an extension on the public API: a crate with one native
widget, `<math>` (guide: `docs/guide/math.md`). It takes MathML Core as the
element's content, or a TeX subset in `tex="..."`.

- **One tree.** MathML (`mathml.rs`, a small XML reader of its own) and TeX
  (`tex.rs`) parse into the same tree (`tree.rs`: rows, identifiers,
  numbers, operators, fractions, roots, scripts, limits, tables, spaces,
  styles, enclosures, errors). The layout, the MathML writer and the spoken
  text read only the tree. TeX spaces atoms by class and MathML by the
  operator dictionary and the place in the row; where the two differ (a
  sign after an operator, the thin space of a function name) the TeX
  parser writes the answer into the tree (`form`, `lspace`, `rspace`).
- **The font decides the numbers.** `rf-text` reads the OpenType `MATH`
  table (`Font::math()`, `math.rs`): the constants, per-glyph italic
  correction, accent position, extended shapes and cut-in kerning, and
  the bigger variants and part assemblies of a glyph. Nothing is copied:
  each value is read from the table bytes with bounds checks.
- **Layout** (`layout.rs`) follows MathML Core, which is appendix G of the
  TeXbook with the font's numbers: display and inline style, three script
  sizes (`scriptPercentScaleDown`), cramped style, the shifts and gaps of
  scripts, fractions, stacks, limits and radicals, accents at the glyph's
  attachment point. A row lays out its fixed children first and then
  grows its stretchy operators to cover them: the smallest variant that
  is long enough, else an assembly whose extenders are repeated and whose
  overlaps take up the rest. A delimiter may be a little shorter than
  its content (TeX's `\delimiterfactor`). Every node becomes a box; its
  glyphs and rules are items in one list that the parent moves into place,
  so nothing is laid out twice and a formula is one allocation that grows.
- **Alphabets are characters.** `mathvariant` and `\mathbb` map a letter
  to its code point in the Mathematical Alphanumeric Symbols block
  (`alphabet.rs`); a single-letter `mi` is italic this way. There is no
  bold or italic font.
- **The operator dictionary** is kept by category, not by entry
  (`opdict.rs`): about ten categories with code point ranges give the
  form's spaces and the stretchy, symmetric, large and movable-limits
  flags.
- **Caching.** The widget keeps the tree (parsed when `tex` or the
  content changes) and the layout (made again when the tree, the font,
  the font size or the style changes; the colour is not part of it).
  Painting writes glyph runs and rules into the engine's per-node display
  list, which frames share with `Cmd::List` (§2.4.4). A redraw makes no
  commands, a new colour paints without a layout, an edit touches one
  formula. Glyph ink boxes are kept per `Ui` (reading an outline is the
  costly part of a first layout).
- **In text.** A `math` child of a `text` is a box in the line. Its
  baseline is the formula's (a hook, below), rounded to a whole pixel
  like hinted text; the axis (fraction bars, minus signs) follows from it.
- **The font is an optional asset.** Latin Modern Math (GUST Font
  License, 734 KB, not subsetted, `crates/rf-math/fonts`) is built into
  the crate behind the feature `bundled-font`. `rf_math::register` adds it
  with `FontBytes::from_static`: no copy, only the table directory is
  read (5 µs), and pages are loaded when glyphs are. An app that does not
  register the type has no math font, and `rf-markdown` registers it with
  the first formula of a document. Another math font is chosen with
  `register_with_font`, `math-font`, `--rf-math-font` or `font-family`.
- **Selection and copy.** A formula is selected as a whole, by the
  engine's text selection (2.4.4): the widget says `Selectable::Whole`
  and gives its source as text and MathML as HTML in `copy`. `user-select`
  decides, as for text; the widget has no selection code.
- **Accessibility.** The role `math` (AT-SPI `ROLE_MATH`) and a spoken
  form made from the tree (`speech.rs`) as the name: "fraction a over b
  end fraction".
- **Editing is opt-in** (`editable`, `edit.rs`). The editor works on the
  same tree in a normal form: every place to type into is a row (a
  numerator, a script, a cell, the inside of fences; fences are a row of
  open sign, row, close sign; a number is one item per digit). A position
  is a path of (item, row of the item) and a place in that row, so a
  selection is always a run of whole items of one row: it cannot cut a
  fraction in half. Templates, Backspace and the commands change the tree
  and keep whole snapshots for undo (formulas are small). The layout of an
  editable formula (`layout_edit`) marks the box of every node with an
  item that moves with the node's items (keyed by the node's address in
  the tree that was laid out), and draws empty rows as open boxes;
  `Geometry` turns the marks into caret places per row for the caret, the
  selection, clicks and Up and Down. The formula goes out as MathML (the
  `text` property, so a `{bind}` follows) or as TeX (`tex::write`: the
  linear form for the clipboard and screen readers). A formula that is not
  editable lays out as before, with no marks.

What the engine got for this, each small and useful to other widgets:

- `NativeWidget::baseline`: a widget inside text names its baseline
  (before, only boxes with text inside had one);
- `Painter::glyphs`: glyphs placed by the widget, one draw command (a
  text layout cannot give the parts of a stretched bracket);
- `WidgetCx::fonts` and `WidgetCx::font`: the font collection and the font
  of a text style;
- `FontBytes::from_static`: a font from bytes of the program, not copied;
- markup: the content of `<math>` is kept as written (MathML is another
  language inside the markup, as in HTML; `<textarea>` has the same kind
  of rule);
- the role keyword `math`.

Stylesheets cannot set a native widget's own properties (the widget does
not see sheet values), so `math-style` and `math-font` are properties of
the node, and sheets use the inherited variables `--rf-math-style` and
`--rf-math-font`.

Measured (11 display formulas at 18 px, release, Ryzen,
`cargo run --release -p rf-math --example math`):

| Step | Time |
|---|---|
| Register the type and the font | 5 µs |
| Parse TeX, per formula | 3 µs |
| Layout, per formula: first / again | 11 µs / 4 µs |
| First frame of the sheet (19 formulas): update, display list | 0.7 ms, 0.03 ms |
| Redraw (new display list, no formula changed) | 6 µs, no formula painted |
| One formula edited: update and display list | 17 µs, one formula painted |

Gaps: no caret or partial selection inside a formula; the font's script
forms (`ssty`) are not used; no line breaking of formulas; tables are
basic; `\newcommand` and equation numbers are missing.

## 6. Dependencies and platforms

| tier | allowed |
|---|---|
| core | std, raw bindings to OS and GPU APIs (Vulkan bindings will be generated from `vk.xml` by `rf-gen`) |
| optional features | small pure-Rust crates such as `harfrust` (image decoders, D-Bus and the screen reader bridges are our own: `rf-image`, `rf-dbus`, `rf-access`) |
| never | wgpu, winit, lyon, vello, usvg, tokio, serde in the core |

**Platforms**: Windows, macOS, Linux, the web (WebAssembly in a browser,
section 6.1.2), iOS and Android.

- `rf-platform` is optional. The core supports **embedding mode**: the host
  passes in a native surface and input events. This lets mobile apps put
  renderfi inside existing Swift or Kotlin apps.
- Text input (IME) needs small native shims: `InputConnection` in Java/Kotlin on
  Android, `UITextInput` in Objective-C on iOS, TSF on Windows,
  `NSTextInputClient` on macOS, and text-input-v3 on Wayland.
- Mobile also needs touch gestures, safe areas, the on-screen keyboard,
  app lifecycle events, and VoiceOver and TalkBack support.
- Docked layouts must collapse into tabs on small screens (CSS `@media`).

### 6.1 How platform code is kept apart

- The public API is the same on every OS. Public types and functions never
  have `#[cfg]`. Enums that name platform things (like `RawHandle`) keep all
  variants everywhere; a variant is only created on its own OS.
- Each OS lives in one module behind one `#[cfg(...)]`:
  `rf-platform/src/backend/{headless,wayland,x11,windows,macos,ios,android}`.
  Every backend implements the same private traits (`BackendImpl`,
  `WindowImpl`). One function picks the backend at start-up.
- Adding an OS = one new gated module + one block in that function. The
  checklist is below.
- Code that needs no OS call lives outside the backend's folder, once, and
  has unit tests that run on every OS: X keysyms (`keysym.rs`), characters
  and Apple key codes (`keycode.rs`), Windows virtual keys (`vkey.rs`), UTF-16 (`utf16.rs`), clipboard format choice
  (`backend/clipboard.rs`), Windows clipboard data layouts
  (`backend/win_formats.rs`), the pre-edit event order (`backend/ime.rs`),
  redraw pacing (`backend/pacer.rs`), popup placement (`backend/popup.rs`).
- **Windows** (`backend/windows/`, see `docs/platforms/windows.md`): Win32
  with hand-written bindings. The message loop runs on its own stack (a
  fiber), so the pull API (`wait_events`) keeps returning while Windows is
  inside its own resize, move or menu loop, and the app draws during a
  resize. Per-monitor DPI version 2. IMM32 for input methods (TSF later).
  OLE for drag and drop, with COM objects written by hand.
- **Sizes.** `Window::physical_size()` is the size to draw. Window systems
  that count in logical pixels (Wayland) give `ceil(logical * scale)`;
  those that count in device pixels (Windows) give the exact client size,
  which need not be a whole logical size at a fractional scale. Apps use
  `physical_size()` and divide by the scale for layout.
- **Appearance.** `Platform::appearance()` gives the desktop settings an app
  should follow: dark mode, the accent color, reduced motion, high
  contrast. There is no event: when a setting changes, every window gets a
  `RedrawRequested`, and the app asks again when it draws (the same rule
  as `Window::subpixel()`). Backends keep the answer, so the call is
  cheap. Windows: the registry (`AppsUseLightTheme`), DWM (accent),
  `SystemParametersInfo`; re-read on `WM_SETTINGCHANGE`. Wayland and X11:
  the settings portal on the session bus (`rf-dbus`), read by one thread
  that starts at the first call and then sleeps until a setting changes;
  `GTK_THEME` without a portal. macOS: `NSApplication.effectiveAppearance`.
  Headless: `Platform::inject_appearance`. `RF_COLOR_SCHEME` overrides
  dark or light.
- Native libraries (libwayland, libX11, libxkbcommon) are loaded at run time
  with `dlopen`, so a binary still runs headless on machines without them.
- **Optional system libraries go through `rf-syslib`.** Each library is a
  table of function pointers, written once with the `syslib!` macro (one
  list of C signatures, variadics allowed). The table is filled one of two
  ways, chosen by a cargo feature of the crate that uses it: by `dlopen` at
  run time (the default on desktops: a missing library is a clear error,
  not a crash), or by normal or static linking at build time (an `extern
  "C"` block; needed on iOS, where apps may not load libraries). The code
  that calls the functions is the same either way. libcurl (`rf-http`,
  features `curl-dynamic`, `curl-static`, `no-curl`) is the first user.
- Moving Vulkan, Wayland and X11 onto it: today `rf-vulkan/src/loader.rs`
  and `rf-platform/src/backend/linux_sys.rs` have their own dlopen code, and
  `linux_sys.rs` already has a `dylib!` macro of the same shape. Replace
  `dylib!` with `syslib!` (parameter names, `dynamic:` library names, a
  `linked_if:` feature such as `wayland-linked`) and `Xlib::load(names)`
  with `Xlib::get()`. Wayland also reads data symbols (the
  `wl_*_interface` tables): from `rf_syslib::Library::sym` when dynamic, from
  an `extern { static ... }` block when linked. Vulkan needs only
  `vkGetInstanceProcAddr` in its table; everything else is loaded through
  it, so the rest of rf-vulkan does not change. One difference: syslib
  tables are `&'static` and never close their library, while the old
  loaders close theirs on drop.
- The core crates (rf-core, rf-layout, rf-text, rf-render, renderfi) have no
  OS code at all. They take input events and give pixels or GPU commands.
  CPU-specific code (SIMD) is chosen at run time inside fatmap.
- macOS is written this way (`backend/macos/`, AppKit through the
  Objective-C runtime with our own `rf-objc`, public API only). How to
  build, run and test it by hand: `docs/platforms/macos.md`.

**Adding a platform: the checklist.** The macOS backend is the newest
example of each step.

1. **The module.** `rf-platform/src/backend/<os>/` behind one
   `#[cfg(target_os = "...")]` in `backend/mod.rs`. It implements
   `BackendImpl` and `WindowImpl` and has a `connect()`. Add its block to
   `backend::native`, and its variants to `Backend` and `RawHandle` (never
   gated: every OS sees every variant).
2. **Raw FFI in one place.** Declare the OS functions by hand in the
   module's `ffi.rs`. Helpers that other crates need too go in a small
   crate of their own (`rf-objc` for Apple: the Metal renderer and the
   accessibility bridge use it as well).
3. **The event loop contract.** `wait_events` blocks in the OS until an
   event, the timeout or a wake-up: an idle app does no work. A `Waker`
   works from any thread. A new window gets `Resized` (with the scale) and
   `RedrawRequested` first. `RedrawRequested` comes at most once per screen
   refresh (the system's frame callback, or `backend/pacer.rs` where it
   has none). A scale change is a `Resized`. A window stays safe to use
   after its `Platform` is dropped.
4. **Input through the shared tables.** Keys: `keysym.rs` (X keysyms) or
   `keycode.rs` (characters, Apple key codes); add a table there for a new
   key code set, with tests. Characters are reported without modifiers
   (`Char('1')` plus shift). Text comes as `Event::Text`, never as keys.
   A layout's AltGr key is not `ctrl` + `alt`. One wheel notch is
   `backend::WHEEL_NOTCH_PX`. Windows virtual keys are in `vkey.rs`.
   The OS's shortcut modifier is `Modifiers::command()`.
   The pointer lock (`WindowImpl::set_pointer_lock`): hide and hold the
   cursor, send the mouse's raw motion as `PointerDelta` (say the unit in
   the docs of the event), stop `PointerMoved` meanwhile, put the cursor
   back at unlock, and end the lock with `PointerLockChanged` when the
   window loses the focus. Packet decoding without OS calls goes in
   `backend/pointer_lock.rs`, with tests.
5. **Input methods.** Feed every IME update to `backend/ime.rs`
   (`Preedit::update`), which makes the `ImePreedit` and `Text` events in
   the same order on every OS. Place the candidate window from
   `set_ime_cursor_area`.
6. **Clipboard and drag and drop.** Map the OS's format names to MIME
   types; `backend/clipboard.rs` picks formats and builds the answers
   (`pick`, `Answer`). Every request gets exactly one answer.
7. **Popups.** If the window system does not place popups itself, use
   `backend/popup.rs` (`place_popup`). A popup with a grab closes on a
   click elsewhere.
8. **The look of the system.** `BackendImpl::appearance` (dark mode, accent
   colour, reduced motion, high contrast), a redraw of every window when it
   changes, and `WindowImpl::subpixel`.
9. **Pixels.** `present` shows a CPU frame (the fallback always works).
   If the system counts in device pixels, `WindowImpl::physical_size`
   gives the exact size (Windows).
   `raw_handle` gives the GPU backend what it needs; `rf-app` maps it to a
   renderer in one place (`RendererKind::order` and `Renderer::on_window`).
10. **The app's life.** `Event::Lifecycle`: `Hidden` and `Shown` for a
    window that nobody can see (minimized at least; covered and other
    desktops where the system says so), and for the whole app
    (`WindowId::APP`) what the system tells without polling: `Freeze`
    and `Resume` for sleep, `QuitRequested` (refused while
    `crate::quit_prevented()` where the system allows it), `LowMemory`,
    `Online` and `Offline` (`BackendImpl::online`). Tell each change
    once, not once per window. Also `set_maximized` and
    `BackendImpl::monitors` in the units of `Window::position`. The
    table in `docs/platforms/<os>.md` says what is sent
    (`docs/guide/app-lifecycle.md`).
11. **The other crates with OS code.** `rf-term` (pty), `rf-access` (the
    screen reader bridge, one module per OS in `backend/`), `fatmap-sys`
    (the C build). Each has one gated module or branch per OS.
12. **Check it without the OS.** `RF_CHECK_ONLY=1` skips the C build, so
    `cargo check --target <triple>` type-checks the backend on any machine
    (`scripts/check-apple.sh` does it for macOS, `scripts/check_windows.sh`
    for Windows). Keep clippy clean for the target too.
13. **Docs.** `docs/platforms/<os>.md`: how to build and run, what is not
    done, and a manual test list for things a machine cannot check (IME,
    screens with different scales, the look of the system).

### 6.1.2 The web (docs/platforms/web.md)

The web is one more platform, and the rules of 6.1 hold: everything for
it is behind `cfg(target_arch = "wasm32")`, in one module per crate, and
native builds are not changed by it.

- **Target**: `wasm32-unknown-unknown`, with no crates and no generated
  bindings. The program imports and exports plain C functions; the page's
  side is one hand-written file, `web/renderfi.js`. WebGPU objects live in
  a table of the loader and are made from the JSON of their WebGPU
  descriptors, so the loader has no code per pipeline.
- **No fatmap**: the web build has no C code. The renderer is WebGPU only
  (`rf-webgpu`, on the shared GPU builder, shaders in WGSL and checked
  against the GLSL by the shader sync test). The glyph and path sprites
  of the GPU builder are drawn by a small rasterizer in Rust
  (`rf-render/src/raster.rs`) where native builds use fatmap. Vector
  colour glyphs and the CPU renderer are not in the web build. Decided
  2026-11-27: compiling fatmap for the web was too much code for what a
  page needs.
- **No blocking**: a browser never lets a program wait. `wait_events`
  returns at once, and the app's loop is turned inside out: the app gives
  the parts of one turn (`rf_app::App`), and `rf_app::run` is the loop
  natively and the page's callback on the web. The frame clock is
  `requestAnimationFrame`; an idle page asks for no frames.
- **The clock**: `rf_util::time::Instant` everywhere (one type on all
  targets: the standard clock natively, `performance.now()` on the web),
  because `std::time::Instant` panics in WebAssembly. The workspace
  `clippy.toml` forbids `std::time::Instant::now` and
  `std::time::SystemTime::now`; only `rf_util::time` and native-only code
  (with an `allow` and a comment) call them.
- **No threads** for now: worker pools run their jobs on the calling
  thread, and network loads go through `fetch` (`rf_http::web`).
- **Text the app's fonts lack** (emoji, scripts with no bundled font): the
  web build has no system fonts, so rf-app sets a cluster fallback in
  rf-text, and the page measures and draws those clusters on an
  OffscreenCanvas (one call per new cluster, one per size and color).
  Native builds keep their own fallback (§5.3).
- **The website** (`site/`, www.renderfi.com) is built from the same web
  builds by `scripts/build_pages.sh` in a workflow on each push. Its code
  samples, benchmark table and pictures are read from the repository and
  the README (`site/build.py`), so the two cannot drift apart.
- **Tests without a browser**: the program runs in Node or Deno with a
  host of the test in the place of the page. Deno has a real WebGPU, so
  the shaders are compiled and frames are drawn and compared with
  rf-vulkan's (`scripts/test_web.sh`).

### 6.1.1 Data between apps, and several windows

- **Formats.** Clipboard, primary selection and drag and drop move
  `MimeData`: the same data in several MIME types. One pure module
  (`backend/clipboard.rs`) does the format work for every backend: the
  names to offer (text also under the old X11 names), the bytes to send
  for a requested name, which offer to take for what the app wants, and
  the event the received bytes become. Backends only move bytes.
- **Primary selection** (middle-click paste): `Selection::Primary`, on
  Wayland `zwp_primary_selection_v1`, on X11 `PRIMARY`. Windows has none:
  setting it does nothing, asking gives nothing.
- **Windows formats.** One table (`backend/windows/formats.rs`) maps MIME
  types to clipboard formats for the clipboard and for drag and drop: text
  is `CF_UNICODETEXT`, HTML is "HTML Format", PNG is "PNG", `text/uri-list`
  is `CF_HDROP`, and any other type is a format registered under its own
  name. Drops come through an OLE `IDropTarget` per window; with fibers the
  app answers each `DragEnter` and `DragMove` before OLE gets its reply.
- **Drag and drop in.** The platform sends `DragEnter` (with the offered
  types), `DragMove`, `DragLeave`, and `Drop` with the data of the
  accepted type. The app answers each enter and move with
  `accept_drop(type, copy or move)`; in renderfi apps the UI decides:
  `on-drop` and `drop-accept` in the markup, `Ui::drop_accept`, and the
  `:drop-target` state for feedback. Wayland: `wl_data_device` enter,
  motion, leave and drop, `wl_data_offer` accept, set_actions, receive and
  finish. X11: XDND version 5 (status after every position, finished
  after the data is read). A dropped image (`image/png` and the like)
  is decoded by rf-image on a worker into a named image (`drop:N`), and
  the `drop` action's payload names it, so `<image src>` shows it.
- **Large data on X11.** Data bigger than one request (capped at 1 MiB)
  moves in INCR steps, both ways, for the clipboards and XDND: the
  property holds the size, and each delete by the reader asks for the
  next chunk; an empty chunk ends it.
- **Drag and drop out.** A UI drag that leaves the window becomes a system
  drag (`start_drag` with the data and an icon) while the button is still
  held; the UI gets `PointerCancel`, the app gets `DragEnded` with the
  action. The icon is in device pixels at the window's scale. Wayland:
  `wl_data_device.start_drag` with a `wl_data_source` and an icon surface
  (a viewport, or the buffer scale, shows it at its logical size; the
  compositor picks the action from the keys). X11: an XDND source with a
  pointer grab; it follows `XdndProxy`, Shift moves and Ctrl copies
  (resent when the keys change), and the icon is an override-redirect
  ARGB window with an empty input shape (SHAPE) that follows the pointer.
  Calls on other apps' windows catch X errors for a moment, since such a
  window can go away at any time.
- **Several windows.** One `Platform`, any number of windows, one `Ui` per
  window (simple: each window has its own layout, focus and hover). Every
  event names its window. The GPU renderers of all windows share one
  GPU device (`GpuRenderer::share_device`), each with its own
  swapchain and glyph atlas. `rf_app::AppWindow` is the per-window glue.
- **Popups**: `WindowDesc::popup` (parent, anchor rectangle, grab). Wayland
  `xdg_popup` with a positioner (flip and slide), X11 an override-redirect
  window placed and flipped by us inside the monitor under the anchor
  (RandR 1.5 `XRRGetMonitors`, libXrandr loaded at run time), with a
  pointer and keyboard grab. One shared rule (`backend/popup.rs`): a press
  closes every popup it is not in, except the parents of the pressed
  sub-menu. Wayland queues a popup until its parent shows a frame
  (`Window::is_ready`, `Window::frame_presented` for GPU frames), makes
  sub-menus of grabbing menus grab, never grabs on a popup without a
  grab, and without a grab closes popups by the pointer focus. The rules
  of the compositors are listed in `backend/wayland/mod.rs`.
  Windows: an owned window that never becomes active, placed with the same
  code inside the work area of the monitor under the anchor; with a grab
  it gets the parent's key events, and the same press rule closes it (a
  press in another program counts as a press outside).
- Tests use the headless backend only: it keeps its own clipboards, records
  `accept_drop` and `start_drag`, and `inject_drop` delivers what the
  window accepted; popups wait for their parent's first frame and close on
  injected presses, as on the real backends. The protocol parsing
  (Wayland events, XDND messages, INCR chunks, popup placement) is pure
  code with unit tests. No test touches the desktop or its clipboard.

### 6.2 Image files

`rf-image` decodes image files with no dependencies. Its design follows
pandite (`github.com/xls/pandite`, same author), and several of its codecs
are ported from pandite.

- **Providers.** Each format is a `DecoderProvider`: an id, a name, its
  extensions, `sniff` (the first 64 bytes), `probe` (size without
  decoding) and `decode` (with a `CancelToken`). `EncoderProvider` is the
  same for writing (BMP only so far). A new format is a new provider.
- **Registry.** `Registry::standard()` holds the built-in providers. A file
  is matched by its signature first and its extension second (TGA has no
  signature). A provider with the same id replaces the old one;
  `add_decoder_first` puts an app's decoder before the others. If a
  provider answers `Unsupported`, the next matching one is tried, so an app
  decoder can handle only some variants. A panic in a provider becomes an
  error.
- **Output.** Premultiplied 0xAARRGGBB, upright (EXIF orientation applied),
  the `rf_render::Image` layout, so pixels go to `set_image` without a copy.
  16-bit and float formats are reduced to 8 bits (sRGB); HDR values above
  1.0 are tone mapped (ACES fitted by default, or Reinhard, or clip).
  `decode_deep` keeps them: a `DeepImage` of `Rgba16` or half-float
  linear `RgbaF16` samples.
- **Colour.** `color.rs` parses matrix/TRC ICC profiles (JPEG APP2, PNG
  iCCP, TIFF, WebP ICCP) and the PNG `sRGB`, `cHRM` and `gAMA` chunks, and
  converts to sRGB with small tables (3 table reads, a 3x3 multiply, 3
  table reads per pixel, on all cores). An sRGB profile costs nothing; a
  gamma-only profile is one table read per channel. `ColorMode::Raw`
  keeps the stored values. LUT-based and CMYK profiles are ignored.
- **Animation.** `decode_animation` gives an `AnimationDecoder`: frames one
  at a time, composited on the full canvas by one shared `Canvas` (blend
  over or source; dispose keep, clear or previous) for GIF, APNG and WebP.
  `Registry::load` gives a still image or an animation without decoding
  its frames; `decode_animated` collects all frames into an
  `AnimatedImage`.
- **Safety.** No `unsafe`, except the SSE2/AVX2 inverse DCT of JPEG
  (`jpeg/simd.rs`, chosen at run time, tested bit for bit against the
  scalar code). Every length and offset is checked, sizes are
  limited (65535 per side, 2^30 pixels) and checked against the file size
  before large allocations. A fuzz test mutates valid files of every format
  with a fixed seed.
- **Speed.** JPEG: entropy decoding on one thread, then the inverse DCT
  (f32, skips zero coefficients) and the colour conversion on all cores.
  PNG: a table-driven inflate, then the filters, then the colour conversion
  on all cores. The JPEG inverse DCT is an AAN f32 transform with an
  SSE2/AVX2 path; the IDCT, upsampling and colour conversion run per band
  of MCU rows as soon as the entropy decoder has it. 4000 x 3000 JPEG
  (q90, noisy): 52 ms baseline, 190 ms progressive; a plasma "photo"
  36 ms (libjpeg-turbo djpeg on the same machine: 58, 180 and 39 ms;
  output within 3 levels, mean 0.04). A 2000 x 1500 RGB PNG: 22 to 28 ms
  (inflate is about 20 ms of it).
- **renderfi.** `Ui::load_image`, `load_image_file` (C: `rfLoadImage`)
  decode on the calling thread. `load_image_async` and
  `load_image_file_async` decode on up to 4 worker threads; the result is
  shown at the next `update`, and the latest load or `set_image` of a name
  wins. `set_image_loaded_callback` lets an event loop wake up. Errors are
  returned and reported by `take_warnings`. Animated files play: `update`
  shows each frame when it is due on the UI clock, the next frames decode
  ahead on the same workers, an animation waits while its nodes are off
  screen or `playing="false"`, and `next_frame_in` lets an event loop
  sleep until the next frame. Each frame is a new version of the same
  image, so GPU backends upload only that frame.

| id | formats |
|---|---|
| `png` | all colour types and depths, palette, tRNS, Adam7, eXIf orientation, colour chunks, 16-bit deep output, APNG |
| `jpeg` | baseline, extended and progressive, Huffman and arithmetic coding, 8 and 12-bit, lossless (SOF3); any subsampling; restart markers; gray, YCbCr, RGB, CMYK, YCCK; EXIF orientation; ICC profile |
| `gif` | GIF87a/89a, LZW, transparency, interlace, every disposal method, loop count |
| `webp` | lossless (VP8L), lossy (VP8) with alpha, animation (ANIM/ANMF), ICC, EXIF orientation |
| `tiff` | baseline: uncompressed, LZW, PackBits, Deflate; strips and tiles; 1 to 16-bit and float; gray, RGB, palette, alpha; planar; orientation; ICC |
| `bmp`, `ico` | 1 to 32 bits, RLE4/8, bit fields, OS/2 headers, PNG or JPEG inside; ICO and CUR |
| `tga`, `qoi`, `psd`, `hdr`, `dds` | TGA 2.0; QOI; PSD/PSB composite; Radiance RGBE/XYZE; DDS uncompressed, float and BC1 to BC7 (BC6H as HDR) |

Gaps: hierarchical and lossless arithmetic JPEG, LUT-based ICC profiles.
Formats that need large codecs (EXR, AVIF, HEIC, JPEG XL, KTX2, camera
RAW) can be added as providers later.

### 6.3 Asset files

An app's markup, CSS, language tables, SVGs, images and fonts are read
through one `AssetSource` (renderfi `assets/`; guide: `docs/guide/assets.md`).

- **Sources.** `DirAssets` (a folder, with modification times), the bundle
  (`rf-bundle`: a sorted table in the binary, or an `.rfb` archive for C),
  `ChainAssets` (first hit wins), `HttpAssets`, or an app's own type. Paths
  are from the root with `/`, normalized, and may not leave it. URLs go to
  a separate URL source, which is off by default.
- **Sync and async.** `read` answers at once (folder, bundle); an async
  source answers `request` later, from any thread, through an
  `AssetSink`. Local files are read when asked, so a shipped app's first
  frame is complete. Async files never block a frame: one request per
  path, cancelled when no node wants it (checked only while loads run),
  kept in a size-limited cache, applied at the next `update`, and announced
  through `on-load` / `on-error` actions, `asset_events` and the wake
  callback.
- **References.** `<link rel="stylesheet">` and `@import` are parsed by
  rf-markup as imports; a stylesheet slot made of files is put together
  again when a part arrives or changes (imports first, later sheets win).
  A local `<include>` is spliced into the document before building (no
  node left; `Document::files` keeps which file each node came from, for
  error messages); a remote one stays an `include` node that is filled
  later. `svg` / `image` `src` that is not a registered name is a file: the
  frame reports such nodes, and the Ui loads them (`:loading`,
  `placeholder`). Problems are warnings with file and line.
- **Security.** A file from a URL resolves relative paths against itself
  and may only reach its own origin; it can never name a local file.
  Redirects of its loads must stay on that origin too (rf-http asks a
  check about every URL and every address it connects to). Includes nest
  32 deep at most, elements 256 deep (includes counted). Markup that is
  not the app's own is loaded as a sandboxed document: section 6.4.
- **Hot reload.** Files read from a source with modification times are
  watched (inotify on Linux, else polling, on one thread that wakes the
  event loop). Stylesheets, languages, SVGs and images apply in place.
  Markup from `load_markup_file` is rebuilt and replaces the old tree,
  reported as `MarkupReplaced` (node ids go stale): we chose a rebuild over
  "restart needed" because data, bindings and styles carry over and an app
  that keeps node ids can opt out by using `load_markup`.
- **Bundles.** `rf_bundle::embed` in build.rs writes `include_bytes!`
  entries and `rerun-if-changed` lines; files of 4 KiB and more are
  deflated when that saves 10% (our own compressor; the decoder is
  rf-image's inflate, already in every binary). `rf-bundle pack` writes the
  same files as `.rfb` or a C array. The modeler: 28.6 KB of files take
  14.7 KB; the asset code is about 85 KB. No source set means no thread and
  no per-frame work.
- **Network.** rf-http: plain HTTP over `TcpStream` everywhere; HTTPS
  through the OS stack (libcurl via rf-syslib on Linux, NSURLSession on
  Apple, WinHTTP on Windows, Java's `HttpURLConnection` on Android through
  JNI (`rf_http::android_sys`, the Java side `com.renderfi.Net`); Apple
  and Windows untested so far). Apps with their own TLS plug in an
  async source.
- **One connection layer and one HTTP cache for the process**
  (`rf_http::stack`, `rf_http::cache`). The first design made a new
  connection for every request (a new curl handle, a new WinHTTP session,
  a new NSURLSession): each request paid a TCP and a TLS handshake, which
  is most of the time of a small request on a real network. Now the stack
  of each system is made once and kept: one libcurl multi handle driven by
  one thread, one NSURLSession with one delegate that routes by task
  number, one WinHTTP session with a connection handle per host, Java's
  own pool. The layer is in rf-http and not in rf-net, because the core's
  asset loader needs it and must not depend on rf-net; rf-net's transports
  are thin adapters, and a picture and an API call share a connection.
  A stack does one exchange; redirects, cookies and the cache stay in
  shared Rust code above it, so they are the same on every system, they
  are tested on Linux for all, and a `Check` sees every step. For the same
  reason the OS caches (NSURLCache) are off. The cache is a private cache
  by RFC 9111 (freshness, validators and `304`, one answer per value of
  the `Vary` headers), keyed by URL. It guesses a lifetime from
  `Last-Modified` as Chrome does (a tenth of the age); an app has no
  reload button, so `RF_HTTP_CACHE=0` and `CacheMode::NoCache` are there
  for files from a development server. The disk store has no index file
  (the folder is the index, so a crash or an OS that empties the folder
  cannot make it wrong), a size limit from the free disk space, and a
  sweep on its own thread for what is old or of no use. There are
  two rules for sharing: requests with credentials have a partition
  of their own (memory only), and a request with a check gets only what a
  request with a check stored. The disk store is off until the app names
  itself (the library does not know the app's name, and tests must not
  write into the user's cache folder). A request still parks one worker
  thread while the OS stack moves the bytes: a client without any thread
  per request needs a transport interface that does not block, which is
  a larger change (the redirect loop would become a state machine).
- **rf-net (optional, not in the core).** The network layer an app ported
  from the web needs: fetch-style HTTP, WebSockets, Server-Sent Events and
  a small `localStorage` (guide: networking.md). It shares rf-http's OS
  tables (`rf_http::curl_sys`, `rf_http::winhttp_sys`,
  `rf_http::android_sys`, so libcurl is opened once) and adds NSURLSession,
  the browser's `fetch` and `WebSocket`, and a mock. A transport does one exchange and nothing else; the client does
  redirects, cookies (a jar per client) and the `Check` of every URL, so
  they behave the same on every stack. libcurl has no WebSocket API before
  7.86 (and distributions build it without), so on Linux its connect-only
  mode carries rf-net's own framing (RFC 6455). Android has no WebSocket
  client in Java: there a Java `Socket` (`SSLSocket` for wss) carries the
  same framing. Async without a runtime:
  a request is a `Future` fed by a worker thread (up to 32 threads of
  `rf_util::pool`, started when needed and ended when idle; streams get
  their own), and `UiExecutor` runs tasks on
  the UI thread when the platform's wake says one can go on. The C API
  polls with the context's wake callback in `rfUpdate`.
- **Cancel tokens and scopes (rf-util, a small mechanism in the core).**
  `rf_util::cancel::CancelToken` is `AbortController` and `AbortSignal` in
  one type: children, `any`, time limits (one shared timer thread; the web
  checks the time when asked), listeners that leave with their owner.
  `rf_util::promise::Promise` is a one-shot `Future`. rf-http and rf-net
  take a token per request; `UiExecutor::spawn_in` drops a task when its
  token ends. `Ui::scope(node)` is the only core part: a list of (node,
  token) that `Ui::destroy` and each update look at while it is not empty,
  so "stop the work of a screen when it goes" costs nothing until used.
  There are no effects with dependency lists: work starts where its reason
  happens and is tied to a token. In C a token is an `RfCancelGroup`; the
  spec mark `async=callback` makes `rfFetch` awaitable in the bindings
  (guide: async.md).
- **rf-router (optional, not in the core).** Routes and history as React
  Router and the History API have them (guide: navigation.md). The table is
  markup: `<route>` is a template type, so a route's content is built when
  it shows and destroyed when it goes; nested `<route>` elements are read
  once and kept out of the tree. Matching ranks static parts over params
  over splats. Levels that stay keep their nodes. The router writes the
  location into data paths (`route.params.id`), so markup shows it with
  bindings. It never calls the app: it reads actions and input and reports
  navigations. History entries keep scroll places and the focus by node
  place. A `HistoryHost` lets a browser own the history (the web build);
  the C API makes one router per context at `RF_NAVIGATE_START` and turns
  links into `RF_ACTION_NAVIGATE` actions.
- **rf-query (optional, not in the core, 2026-12-08).** React Query's cache
  of server data, because ports wrote it by hand and got it wrong (the
  Litty port: what a write reads again, optimistic updates and rollback,
  invalidation, persisted queries, paged "load more"). The names and the
  rules are React Query's, so a port translates hook by hook (guide:
  howto-query.md). Choices: the data is `rf_util::Json`, as on the web,
  so `setQueryData` code and the persisted text keep their shape; a use
  writes its result into signals under a path (the JSX names:
  `isPending`, `error.message`, `data`), and a JSON array is a list for
  `<repeat>`, keyed by `id`. Fetchers are closures that return futures
  on rf-net's `UiExecutor`; `fetch_json` sends through rf-net. Every call
  only changes the cache and starts work; `poll(ui)` takes answers, runs
  due timers and writes signals, once per turn. Times are on the UI clock
  (`ui.now()`), so tests with `ui.set_time` are exact, and `settle` moves
  the clock to retries instead of sleeping. Garbage collection has no
  timer of its own (it runs at a poll that comes anyway), so an idle
  client has no timer at all. Persistence uses rf-net's `Storage` and the
  web persister's format. Not taken: a typed cache (`Box<dyn Any>`),
  because the web's code works on JSON and the persisted cache must be
  JSON anyway; a data path per query key, because two screens that show
  one query with different `select` need two paths.

### 6.4 Documents that are not trusted (`renderfi/src/sandbox.rs`)

Full text: docs/security.md (threat model, the holes the review found,
policy reference, what is left). Guide: docs/guide/assets.md, "Loading
remote UI safely". Example: examples/remote_ui.

**The rule.** Markup the app ships is trusted and works as before.
Markup from a server, a user or a plugin is loaded with
`Ui::load_document(container, source, &policy)` (C: `rfLoadDocument`) and
is then held to its `DocumentPolicy`. **Trusted markup pays nothing**:
every hook starts with a test that is false while no document is loaded
(an empty map, a `None`).

**How each part is done.**

- **Containment** is one forced flag: the container always clips
  (`FrameState::contained`, set in `style_node`). Painting and hit tests
  walk the tree and honor clips, and there is no z-index or top layer, so
  nothing of the document can be outside. Popups of widgets go into the
  container (`Ui::document_popup_scope`, used by rf-widgets). `modal` is
  refused (attribute and CSS). The badge is drawn when the container's
  clip is popped, so it is over the document. Its frame lies along the
  inside of that clip (the padding box, with the inner radii of the
  corners), so a round corner shows the frame as wide as a side and not
  cut off by the clip.
- **Style isolation reuses the component scopes** (2.8.1), not a second
  scheme: the container is the `host` of the document's nodes, its style
  scope is a number above every type id (`Context::set_document_scope`),
  and the document's sheets carry that scope. `:host` and `::part()`
  rules are dropped, so the container itself is out of reach. One
  addition to rf-markup: `Element::outer_rules`, true inside a document
  whose policy lets the app's styles in.
- **Which node is in which document** is asked by walking up the parents
  (`Ui::document_of`), only for rare things: an action that leaves, an
  image that loads. Styling uses the host field, with no walk.
- **Building** goes through the same `build_element` as all markup, with
  `Sandbox::building` set: elements are checked against the built-in
  types and the policy's list, bindings against the data paths, nodes are
  counted, the host is set. Rows that repeats build later carry the
  document in their template.
- **Limits hold while the work is done.** The parser takes
  `ParseLimits` (nodes, depth, CSS bytes) and stops at the first one
  passed. Images decode under `DecodeOptions::max_pixels`, which every
  decoder checks before it takes memory (a per-thread limit read by
  `ImageBuf::pixel_count` and the allocation helper).
- **Files.** References are resolved by `Ui::document_resolve` (the
  policy's `OriginPolicy`), and each fetch carries a `FetchCheck` to the
  source (`AssetSource::request_checked`): rf-http asks it about every
  redirect and about the address of every connection, which also catches
  a public name that points to a private address. A bundle document gets
  a URL scheme of its own (`rfdoc<random number>://`), so "its own
  origin" is the bundle and nothing else, and `sandbox::allows` lets only
  the document that owns the bundle read it. The same function holds the
  rules for documents without an origin policy (no base: no files; a
  local document: its folder; a remote one: its origin).
- **Actions** are filtered where they leave the Ui (`input`,
  `take_actions`, `activate`, `paste`, `insert_text`, `edit_command`):
  one pass that does nothing while no document is loaded. An action that
  waits in the queue is checked when it is queued too
  (`queue_action_of`), with the document its markup belongs to: its node
  can be the container, or gone by the time the app takes it. Widget
  libraries call `Ui::filter_document_actions`.
- **Signed bundles** (`rf-bundle`): Ed25519 over the archive in a
  trailer; Ed25519 and SHA-512 are written there (RFC 8032 vectors).

**Bugs the review fixed for all markup**: nesting over 256 (the stack
ran out), a selector matcher that took exponential time, redirects that
left a remote file's origin, endless include chains, a same-origin test
that held for unreadable origins, decompression bombs (TIFF tiles; a
caller pixel limit), three SVG crashes, the language server
environment from a workspace file, and the inspection socket (8.2).

**Fuzzing.** `tests/fuzz_documents.rs`: random documents under random
policies; no panic, the limits hold, the picture and the hit tests
outside the container are those of the app without the document.

### 6.5 Cargo features: slim builds

Every optional part of the engine is a Cargo feature, and the default
features of each crate turn everything on (examples and new users get it
all). An app turns the defaults off and lists what it uses; the user guide
page `docs/guide/slim-builds.md` has the list, the presets and a size
table. The rules:

- **Features only add.** No feature takes something away, so feature
  unification can never break a build.
- **Off costs nothing.** A gate sits at the entry point of a part, as
  `cfg!(feature = "x")` where possible: the code behind it is dead at
  compile time and the linker drops it, and the gate itself is a constant.
  Whole modules are `#[cfg]` only where they pull a crate (rf-syntax for
  the code editor, the tool crates in rf-app, rf-lsp and rf-widgets in the
  C library). Gates stay small, so other work rarely conflicts with them.
- **The API stays where it can.** `rf_app::tools::install` exists without
  `tools` and does nothing; `Ui::load_document` without `sandbox` says
  which feature it needs; the inspect and accessibility queries return
  nothing. Code that uses a part compiles the same both ways, except for
  types of a crate that is not built (`rf_profiler::Profiler`).
- **Degrade, do not fail.** No `bidi`: text is laid out left to right.
  No `color-emoji`: colour fonts draw their outlines in one colour. No
  `animations`: style changes jump. Markup that names a widget of a group
  that is off gets an error that names the feature
  (`Ui::explain_missing_element`, used by rf-widgets for its groups and by
  the core for the HTML preset).
- **rf-widgets groups.** `basic` is the router (`Widgets`), popups,
  tooltips and the form widgets. The other groups (`tree-view`,
  `data-grid`, `property-grid`, `dock`, `pickers`, `code-editor`,
  `skins`) build alone; a group that the router calls into
  has a stub module of no-ops for when it is off
  (`rf-widgets/src/widgets/off/`, `rf-widgets/src/off.rs`), so the router
  keeps one code path. Shared pieces (`reuse.rs`, the CSS-variable helpers
  in `skin.rs`, `tree.rs`) are built when a group needs them; scroll bars
  are in the core.
- **The C ABI.** A spec function can say `feature=<name>`. rf-gen then
  writes, into `generated.rs`, a stub for builds without that feature that
  returns `RF_ERROR_FEATURE_NOT_PRESENT`, so every build exports every
  function and the signature checks still cover all of them.
  `rfGetFeatures` reports what is in.
- **Checked before a release.** `scripts/check_features.sh` runs
  `cargo check` on each crate with no defaults, each feature alone, the
  presets and everything. It is not part of `cargo test`.

## 7. Acceptance apps

1. **Modeler**: tools on the left, a toolbar, four 3D views, an inspector with
   collapsible panels on the right, and an animator at the bottom. If it is
   pleasant to build and use, the design fits.
   Milestone 1 renders its static layout: `cargo run --release -p renderfi --example modeler`.
2. **Pandite port**: tests huge textures, a virtualized thumbnail strip, HDR,
   and decoding without blocking the UI.
3. **Terminal** (`apps/vterm`, on `rf-term`): a real vterm. One `text` node
   per visible row with a `span` per color run, absolute boxes for cell
   backgrounds and the cursor; only changed rows are touched.
   200x60 cells, every row changing: about 0.55 ms of UI CPU per frame
   (plain lines) to 2.5 ms (a new color every 4 cells); typing (one row
   changes) about 0.3 ms, nearly all of it the display list (the layout
   of the changed row takes 0.02 ms); see
   `cargo run --release -p vterm --example vterm_bench`.
   The font is the system's monospace font at a size in points, and the
   cell comes from its metrics rounded to device pixels, as in ghostty;
   box drawing, blocks, Powerline and braille are shapes on a per-row
   canvas, snapped to device pixels, so lines have no gaps; underlines
   (single, double, curly, dotted, dashed, in their own color) and
   strikethrough are drawn there too.
   Daily use: reflow on resize (soft-wrapped lines wrap again in the screen
   and the history; the cursor and image anchors stay on their text; the
   alternate screen is not reflowed), selection by word, line and
   rectangle, OSC 52 (reading off by default), OSC 8 links and URLs
   (Ctrl+click opens http, https, file and mailto with `xdg-open`, no
   shell), the kitty keyboard protocol (legacy stays the default), IME
   pre-edit at the cursor (`Ui::set_ime_area` gives the candidate window
   the cursor cell), synchronized output (mode 2026, with a timeout), and
   an `rf-term` terminfo entry (`vterm --install-terminfo`). The terminal
   asks the app for clipboard and link actions as requests, so tests use
   no real clipboard. Rare cell attributes (underline color, link,
   placeholder position) live in a table indexed by 16 bits of the cell,
   so a cell stays 16 bytes. Pty writes run on their own thread.
   Images: the kitty graphics protocol (PNG and any rf-image format, raw
   RGB/RGBA, zlib, chunks, files and shared memory, placements, z-index,
   delete, unicode placeholders for tmux), iTerm2 inline images and sixel. rf-term keeps images and
   placements (anchored to cells: they scroll into the history and are
   erased as in kitty and xterm; each screen has its own; a byte budget
   drops the oldest) and gives new image data to the app, which decodes it
   on renderfi's workers through an rf-image registry (a small container
   decoder handles raw and zlib data). vterm shows each visible placement
   as a clipped `image` node in one of three layers (under the cell
   backgrounds, under the text, over it). Cell sizes are reported in device
   pixels, so an image at its natural size is 1:1 on HiDPI screens. A
   3840x2160 PNG over the kitty protocol: about 20 ms of parsing on the UI
   thread, spread over frames, and 90 ms of decoding on a worker
   (`cargo run --release -p vterm --example images_bench`).

## 8. Performance targets (checked by benches)

- UI CPU time under 1 ms per frame with the four views and all panels at 120 fps;
  no work at all on idle frames.
- Outliner with 100k nodes scrolls at full frame rate (virtualized).
- Cold start under 150 ms.
- Deterministic full-editor screenshot on fatmap in CI on every platform.

### 8.1 Profiling (rf-trace, rf-profiler)

The engine measures itself, and the viewer is made with renderfi.

**rf-trace** (no dependencies) records; it is one switch for the process.

- `zone!("name")` times the rest of its scope. The call site has a static
  id; the record (start, end, id, depth) goes into a ring buffer that
  belongs to the thread (65 536 records, the oldest are overwritten).
  `zone!(z = "a")` and `zone!(z => "b")` time the phases of one long
  function without new scopes.
- `counter!("nodes", n)`, `event!("message", n)`, `frame_mark()`,
  `set_thread_name`. Counters and events do not compute their value while
  tracing is off.
- **Cost** (Ryzen, release, `cargo run --release -p rf-trace --example
  overhead`, measured again 2026-11-27): off, a zone is one relaxed atomic
  load and a branch, about 0.3 ns (a counter 0.03 ns); on, about 15 ns (a
  counter 7 ns); the collector reads about 9.5 ns per record. The feature
  `disable` compiles all of it out. A test keeps the off cost under a
  (generous) bound.
- **Clock**: the CPU's tick counter when it is invariant (measured once
  against `Instant`, 5 ms when tracing is first turned on), else `Instant`.
- A `Collector` reads the buffers of all threads without stopping them and
  keeps the last N seconds as a `Capture`: zones per lane and depth,
  frames (from one frame mark to the next), counter tracks, events.
  Collectors only read, so there can be several.
- A `Lane` is a lane that is not a thread: GPU work, or a tool's own work
  (`LaneKind::Tool` on the CPU, `LaneKind::GpuTool` on the GPU).
- **Work of a frame on another lane.** `frame_number()` is the number of
  the frame being made (frame marks so far). `Lane::frame_zone` adds a
  zone of depth 0 tied to such a number; the collector turns the number
  into the frame's index and keeps the tie as `Capture::work`
  (`FrameWork`). So GPU work shows under the frame that submitted it, also
  when it runs during the next frame (vsync). Saved in the binary file
  after the old fields: older files still load.
- A `Capture` is plain data: `to_chrome_json` (Chrome trace events, for
  Perfetto and `chrome://tracing`), and `save` / `load` (a compact binary
  file; a broken file is an error, never a panic).
- **C API**: `rfTraceSetEnabled`, `rfTraceName` (once per name),
  `rfTraceBegin` / `rfTraceEnd`, `rfTraceCounter`, `rfTraceFrameMark`,
  `rfTraceSave` (`.json`: Chrome trace events, else the binary capture).
  The C++ header has them as `rf::trace::begin` and so on (rf-gen makes a
  namespace for each group of free functions) and `rf::trace::Zone` for a
  scope. The guide shows both (c-and-bindings.md, "Profiling from C").

**What the engine records** (one line each, so they are easy to keep):

| where | zones | counters |
|---|---|---|
| `Ui::update` | `ui.update`, `ui.apply`, `ui.style`, `ui.layout`, `ui.text`, `ui.display_list`, `ui.accessibility` | `nodes`, `restyled nodes`, `relayout`, `new boxes` (boxes the incremental layout changed) |
| input, widgets | `ui.input`, `native.event`, `widgets.input`, `widgets.frame`, `dock.frame` | |
| native widgets | `native.measure`, `native.paint` | `native commands` |
| text fields, images | `textarea.layout`, `image.decode` (worker threads) | `images decoded` |
| GPU builder | `gpu.build` | `instances`, `glyphs`, `sprites drawn` |
| Vulkan (CPU side) | `vk.record`, `vk.submit`, `vk.acquire`, `vk.present`, `vk.wait_gpu` | `draw calls`, `upload bytes`, `atlas bytes`, `target fills` |
| Direct3D 12 (CPU side) | `d3d12.record`, `d3d12.submit`, `d3d12.present`, `d3d12.wait_gpu`, `d3d12.shader` | the same |
| CPU renderer | `cpu.render` (`cpu.damage`, `cpu.record`, `cpu.flush`, `cpu.text`, `cpu.shadow`, `cpu.image`), `cpu.present`, `soft3d.render`, `targets.fill` | `glyphs` |
| rf-app | `app.draw`, and the frame mark after each present; `profiler.window`, `profiler.layout` (the profiler's own window, on its lane, no frame mark) | |
| rf-term, vterm | `term.parse`, `vterm.sync` | `term bytes` |

**GPU time** (`GpuZones` in `rf-render/src/gpu/backend.rs`, shared by the
backends; the Vulkan part is `rf-vulkan/src/timing.rs`). While tracing is
on, a frame's command buffer writes timestamps around its parts:
`gpu.frame`, and inside it `gpu.upload`, `gpu.mesh3d` / `gpu.target` per
filled render target, and `gpu.ui_pass`. Each frame in flight has its own
queries. The results are read without waiting when a later frame begins
(a slot's results are ready before the slot is used again). The zones go
to a lane called "GPU"; `gpu.frame` is tied to the CPU frame that
recorded it (`Lane::frame_zone`). The profiler's overlay has a zone of its
own, `gpu.overlay`, on the lane "GPU tools". While tracing is off no
query is written or read. The validation layer with synchronization
checks stays quiet.

GPU ticks are mapped to the CPU clock with `VK_EXT_calibrated_timestamps`,
once per traced frame (a few microseconds; the GPU's tick rate is only
known to about 0.01 %). Without the extension (`VulkanOptions::
calibrated_timestamps: Some(false)` forces this path, and a test runs it
next to the calibrated one) the `SubmitClock` places frames: a frame cannot
start before its submit call began, so every frame gives a lower bound,
and the largest is kept (a frame that waited behind GPU work is placed
where it ran, not at its submit); a wait for a frame that blocks gives an
upper bound, and a frame is put between the two. In the test the two
ways agree to within a few tens of microseconds, also under the
validation layer, whose submit call takes about 70 us. (Before, each frame was put at the end of
its submit call: frames that waited on the GPU were placed too early and
overlapped the frame before.)

**rf-profiler** is the viewer: `Profiler::new(&mut ui)`, then
`profiler.event(&mut ui, &input)` before the app uses an input event,
`profiler.frame(&mut ui)` once per loop turn, and a draw that puts the
viewer on top. In an app with a native window it is an add-in of the UI
(`rf_app::tools::install`, one line; see "Add-ins" below), and the app's
loop has no call for it. `RF_PROFILE=1` records from the start,
`RF_PROFILE=open` also opens the viewer, `RF_PROFILE=window` opens it in
its own window (`Options::mode`).

- **Three places** (`rf_profiler::Mode`): over the app's window
  (`Overlay`), a panel of the app (`Panel`, `Profiler::mount(ui, node)`;
  the modeler: a tab beside the timeline), or a top-level window of its
  own (`Window`). The viewer moves at any time and keeps the capture, the
  selection, the zoom and pause: `Profiler::set_mode` (over the app and
  the own window: the same viewer UI, only a class changes; from or to a
  panel its nodes are made again in the other UI, the model stays). The
  toolbar's Detach puts it into its own window, Attach back where it came
  from; back into a panel is the app's job (`Profiler::take_request`, the
  viewer waits over the app meanwhile). The modeler's View menu has
  "Profiler over the Window", "Profiler Panel" and "Profiler in its Own
  Window" (check marks follow the viewer; choosing its place again hides
  it).
- **Ctrl+Shift+P shows and hides the viewer where it is** and never moves
  it (also in its own window). Hidden in a panel, the panel is the app's
  to remove (the modeler does). After the panel is gone the key opens it
  over the app.
- **Its own window** (rf-app's `ToolAddIn`): made with the platform-neutral
  `Platform::create_window` (Wayland, X11, Windows, macOS; headless in the
  tests), drawn by `Renderer::for_tool_window`, which shares the app's GPU
  device (`share_device`, a swapchain of its own) and uses the app's fonts.
  It is resizable; its size and place are remembered for the session
  (`Window::position` and `WindowDesc::position`; Wayland places windows
  itself, so there only the size comes back). Closing it closes the
  viewer. If no window can be made, the viewer goes back over the app.
- **Its own window measures clean.** Its frames are not the app's: no
  frame mark; its style, layout, drawing and present run inside the
  profiler's lane (`Profiler::window_frame` lays it out on the lane before
  it knows whether to draw). Its GPU time goes to "GPU tools" and is tied
  to no app frame (`set_tool_timing`, `GpuZones::set_tool`). Its present
  does not wait for the display (`set_vsync(false)`: Vulkan mailbox, else
  immediate; Direct3D 12 sync interval 0; Metal without display sync), so
  a hidden or covered profiler window cannot block the app's loop. It has
  its own pacing: it draws when its picture changed, that is ten times a
  second while live, never while paused, and input over it at most 60
  times a second; its changes never make the app's window draw. A test
  checks that no zone of the app's lane runs during the window's work.

- **Over the app the viewer is a UI of its own** (`Profiler::ui`). It
  shares the app's fonts and takes the app's theme values (the CSS
  variables at the app's root). The renderer draws the app's display list
  and then the viewer's into the same frame (`Profiler::overlay`,
  `rf_render::Overlay`, `GpuRenderer::present_frame` on every GPU
  backend; the CPU renderer draws it with `Ui::render_over`). Its style,
  layout, display list and drawing run on the profiler's lanes, so the
  app's zones hold only the app's work, and its GPU time goes to the lane
  "GPU tools" where the backend has per-pass GPU times. Docked,
  the panel is part of the app's UI: its layout counts as the app's. In
  its own window nothing of it is in the app's frame.
- **Not modal by default.** The viewer covers the lower part of the
  window and the app keeps working above it. It takes the pointer over
  its own area (a drag that began in the app stays the app's), the wheel
  where the pointer is, and the keys after a click into it; a click into
  the app gives them back. When the pointer moves onto the viewer, the
  app's UI sees it leave. `Options::modal` (or `set_modal`) covers the
  whole window and takes all input, as before.
- **Live while the app is idle.** `Profiler::timeout` is how long the
  app's loop may sleep before the next look for new records (ten times a
  second while the viewer is open and live); apps add it to their loop's
  timeout. A look that finds nothing draws nothing.
- **Save and Load** use the path field, or with `Options::ask_for_files`
  a `FileRequest` the app answers (`file_chosen`). `rf_app::ProfilerFiles`
  answers them with the desktop's file dialogs (rf-services); the modeler
  uses it.

- Four native widgets (§2.4.4) paint from one model: **frame bars** (CPU
  time colored by the 120 and 60 fps budgets, GPU time, click and drag to
  select), the **flame chart** (lanes per thread, the GPU and the viewer;
  Ctrl+wheel zooms at the pointer, a drag pans; hover shows name,
  duration, self time and thread), the **zone table** (count, total,
  average, max, self; sort by a click on a title; a filter box; a click
  marks the zones of a name in the flame chart) and **counter graphs**
  (hover shows the value, the time and the frame).
- GPU time in the frame bars is the GPU work the frame submitted
  (`Capture::work`), less the viewer's own GPU work; captures without ties
  take the GPU work that began in the frame.
- Pause, Capture, Save, Load and Export JSON. Records that were
  overwritten before the collector read them are counted in the toolbar
  ("1234 records lost").
- Labels in the flame chart, the table and the counters are measured with
  the real fonts (`flame::fit_text`, cut with "…" after the last letter
  that fits), not a guessed letter width.
- `rf_profiler::flame` draws and hit-tests a flame chart over any
  `FlameSource` and an `rf_charts::TimeAxis` (the one time-axis type);
  the ruler above it is the rf-widgets `time-ruler` in its `time` format
  (`250 µs`, `1.5 ms`), and the grid lines follow the ruler's steps.
- **The viewer does not count as the app.** Its work (gathering records,
  its input, its UI, the paint of its widgets, drawing it) runs on a lane
  of kind `LaneKind::Tool` called "profiler", its GPU time on "GPU tools".
  The frame bars take that time out of the app's CPU and GPU time.
  Closed, it costs one branch per call. Open and live (measured again
  2026-11-27 with the demo, on a busy machine): it gathers every frame
  (about 10 us) and refreshes ten times a second (about 0.4 ms for 10 000
  zones, plus 30 to 200 us of paint per widget, and 0.3 to 0.8 ms for the
  viewer's own style, layout and drawing); an idle app stays idle.
- `cargo run --release -p rf-profiler --example demo` runs a made-up
  workload and writes pictures of the viewer, a Chrome JSON and a capture
  to `out/profiler/`.

### 8.2 Modes, inspecting, automation and the layout editor (rf-inspect, rf-inspector, rf-tool, rf-editor)

Guides: docs/guide/inspecting.md, docs/guide/editing-layouts.md. The rule for all of it: **an app that
does not use it pays nothing**.

**Who may use the socket** (docs/security.md). It is off in a release
build unless the app asks for it in code (`Protocol::LocalOnlyInRelease`): no
environment variable alone turns a shipped app into something a client
can read and drive. It listens only locally (a Unix socket in the user's
folder, or 127.0.0.1), refuses peers that are not local, and answers
nothing before `Inspector.attach` with the token (compared in constant
time; anything else gets one error and the connection ends). A client has
5 seconds to attach; lines and connections have limits. The folder must
be the user's own real folder, and the endpoint file is always made new.

**Modes.** An app runs in release, debug or editor mode (`Ui::mode`,
`rf_util::Mode`; debug includes the editor, as in game engines). It comes
from `Ui::set_mode`, else `RF_MODE`, else the build profile. Everything
asks the same value: code (`is_debug`, `is_editor`), CSS (`@media
(renderfi-mode: debug)`), markup (`debug-only`, `editor-only`), native
widgets (`WidgetCx::mode`), C (`rfGetMode`, `rfSetMode`,
`rfWidgetGetMode`). Mode rules are dropped when the style index is made
(`StyleIndex::for_mode`), and mode-only elements are not built at all, so
neither costs anything afterwards.

**Source positions.** The markup and CSS parsers can keep byte spans
(`ParseOptions::spans`): per element the whole node and the start tag,
per attribute the attribute and its value, per rule the rule, the
selectors and the block, per declaration the declaration and its value.
They are kept beside the parsed data, in two flat arrays per document or
sheet (`DocSpans`, `SheetSpans`; 12 to 20 bytes per item), with the file
each range of nodes or rules came from. A `Ui` asks for them only in
debug and editor mode (or `set_source_positions`); in release mode the
parsers store nothing and the structs are one pointer bigger. A node
remembers its markup node as (document, index), 16 bytes, in a map that
is empty in release mode. The inspector shows `theme.css:42` from this,
and the layout editor writes changes back into the files with them.

**Tool questions to the engine** (`renderfi/src/inspect.rs`):
`matched_styles` (own values, rules in cascade order, inherited; each
declaration active, overridden or disabled), `computed_style`,
`box_model`, `node_at` (a hit test that also finds nodes that take no
pointer), `set_highlight` (the box-model mark, drawn as part of the
frame; the old debug overlay is the same code with another look).

**Live style edits.** `Ui::edit_style(target, property, change)` keeps a
list of edits, one per property of a target (a rule or a node). The
stylesheets stay as loaded: the edits are laid over copies of the sheets
when the style index is made. So an edit can be listed, taken back and
written out as a diff, and it survives a hot reload: a rule is named by
its sheet, selector text, `@media` text and occurrence, not by an index.
After an edit only the nodes the rule's selectors match are restyled
(`invalidate_style_of`), and layout does the rest incrementally. Nothing
is written to files here; the layout editor's save does that.

**The protocol** (`rf-inspect`) is the one access path of all tools. It
is JSON, one message per line, over a Unix socket (TCP on 127.0.0.1 on
Windows or on request), announced by a file with a random token in the
inspection folder. Names and shapes follow the Chrome DevTools Protocol
where they fit (DOM, CSS, Overlay, Input, Page, Accessibility), and the
`Renderfi` domain adds reflection, a text snapshot for AI agents, and
find / click / type / wait by role and name (the locators and the "a user
could click this" rules of rf-testkit). It is not CDP and does not claim
to be.

- The **agent** answers methods on a `Ui` (`Agent::dispatch`). The socket
  **server** only moves text on its threads; requests are answered on
  the UI thread in `Server::serve`, once per turn of the loop, in order.
- Input methods queue input; the host feeds it through the app's own
  event path (the add-in injects it as window events), and the
  answer is held until the app handled it. `Renderfi.waitFor` is checked
  again each turn until it holds or times out. Nothing blocks a frame.
- Change events are per connection and per domain (`DOM.enable`,
  `CSS.enable`), made by comparing four version numbers per turn.
- Off unless debug or editor mode or `RF_INSPECT`: then no socket, no
  thread, no file. On and idle, a turn costs one atomic load (2 ns).
- `tools/rf-inspect` is the command-line client (it builds without any
  UI code: the crate's `agent` feature is off).

**The inspector** (`rf-inspector`) is the protocol's first client: it
only calls `Agent::call` with method names and JSON, in the same process.
A remote copy needs another transport and nothing else. Its panel is
described with `Ui::build` from the JSON answers, refreshed when the
app's versions change (at most ten times a second while an animation
plays).

**The tool host.** `rf-tool` holds what the profiler and the inspector
share: the three places (`Mode`: over the window, a panel, an own
window), the placement state (`Placement`), a tool's own UI with the
app's fonts and theme, the input routing over the app (`Router`), the
lane scope for the tool's own work, and the `Tool` trait.
rf-app hosts any `Tool` as an add-in (`rf_app::tools::ToolAddIn`): events,
frames, own windows on the app's GPU device, overlays drawn after the
app's list on the tool's lane. The profiler and the inspector both keep
their place in a `Placement`: there is one such state machine.

**Add-ins** (`rf_app::AddIn`). Developer tools must not need lines in the
app's loop: apps forget them, and there are four forms of loop (a loop by
hand, `AppWindow`, `App` with `run`, and the C API's `rfRun`). So a tool
is an add-in that lives in the app's `Ui`, and the building blocks all
four forms share call it: `Ui::input` (every input, before the UI),
`FrameClock::event` (events taken before the app looks: shortcuts, the
tool's own windows, keys while a tool's field has the keyboard, the
pointer over a tool), `FrameClock::begin` (the tool's turn),
`FrameClock::timeout`, and `Renderer::draw` (the overlays, also with a
render thread). The core has one generic slot for this (`Ui::set_hook`,
`renderfi::UiHook`): one pointer, one branch per input when it is empty.
The clock sees events but not the UI, so each host leaves a small summary
of what its add-ins claim in a thread-local table that the clocks read.
An add-in opens windows through `Window::platform` (rf-platform: another
handle to the window system of a window), so the app does not have to
pass the platform. `rf_app::tools::install(&mut ui)` puts the profiler,
the inspector, the layout editor and the protocol in; `RF_TOOLS=1` or
`RF_MODE=debug` does it with no line. Add-ins belong to the thread that
added them (the `Ui` is `Send`; on another thread they sleep).

**The layout editor** (`rf-editor`; the user's rule: "like Godot, there is
always an isEditor query") edits an app in editor mode while it runs and
writes the changes into its `.rfml` and `.css` files.

- **Two things change together, and the tree is never built again.** An
  operation (set an attribute, move, insert, delete, wrap, unwrap, save
  as component) makes text edits in the file's text (`source.rs`), parses
  the new text, and checks that the parse has exactly the nodes the
  operation expects. Only then it changes the live nodes: `Ui::set`,
  `insert_child`, a detach. The app keeps its node ids and its state,
  which an app like the modeler needs (it holds node ids everywhere). The
  other way, to write the file and load it again, was not taken: it
  replaces the tree, and most apps cannot take a new tree.
- **Only the bytes of the change.** Each edit is a byte range and its new
  text. An attribute's value changes inside its quotes; a declaration
  changes inside the `style` attribute; an element that moves takes its
  lines with it and gets the indentation of its new siblings. Comments,
  blank lines and attribute order stay.
- **Which node is which element.** `Ui::node_source` gives the byte span
  in the text that was loaded. After the first edit those offsets are
  old, so the editor keeps, per parse the engine made (`NodeSource::doc`),
  a table from that parse's node indices to the indices in the text of
  now, and brings the tables up to date with each edit from the node
  list the operation built. Nodes the editor made (an insert, a copy, a
  node that moved to another file) are in a table of their own. An
  included file is a file of its own with its own tables, so an edit of
  an included node lands in the included file.
- **Undo** is `rf_app_kit::undo::UndoStack`. A step holds the text of
  each touched file before and after (shared between neighbour steps),
  its tables, and the live changes with their reverse: a property's old
  and new value, a node's old and new place. A deleted node is detached,
  not destroyed, so undo puts the same node back; it is destroyed when no
  step holds it any more. Quick changes of one value (typing, a handle
  drag) merge into one step.
- **CSS.** A node's own style is its `style` attribute: markup, written
  at once. A rule edit stays the engine's live edit until the save: then
  `css.rs` finds the rule again in the file's text (its place among the
  file's rules, `StyleRule::file_rule`, and its selector text) and
  changes the declarations in place. The save writes the files, lets the
  hot reload bring the stylesheets back, and ends those live edits. New
  rules ("extract to class") go to the end of a stylesheet file.
- **What cannot be written** (a bundle, a URL, markup given as text in
  code: `AssetSource::file_path` is `None`) is still edited live and
  shown as a diff; the save skips it with the reason, and an export
  writes the text to any path. `Ui::load_markup_as` gives text that the
  app read itself its file name without watching the file. In debug and
  editor mode the engine keeps the text of markup that has no file
  (equal texts once), so that there is something to export.
- **The pointer** (`Canvas`): a click selects, handles resize (`width`
  and `height`, or `flex-basis` / `flex-grow` along a flex parent's
  direction), padding, margin and gap handles, a drag moves with a drop
  mark, Ctrl copies. The canvas draws nothing itself: it gives the
  engine a list of shapes (`Ui::set_marks`: fills, outlines, labels),
  drawn after the frame, and the same geometry is what gets hit
  (`handles`, `handle_at`). The engine knows nothing about editing.
- **One access path.** Every operation is a protocol method (`Editor.*`,
  `DOM.moveTo`, `DOM.copyTo`, `DOM.removeNode`, `DOM.insertMarkup`,
  `DOM.wrapNodes`, `DOM.unwrapNode`, `CSS.extractClass`); the inspector's
  editor panels (palette from reflection, typed attribute fields,
  classes, the file diff with Save) and `rf-inspect edit ...` only call
  those. In editor mode the old methods that set an attribute or a
  node's own style write to the markup too.
- **Cost.** Off: the editor is not made, and the host has one more
  branch per event. On: an attribute edit of the modeler's page 0.3 ms
  (parse of the file's text and the layout), the marks 0.06 ms per turn.

Numbers (release, 2026-11-27, the modeler with 906 nodes, a busy
machine): an idle protocol server 2 ns per loop turn; a disabled
inspector 4 ns for an event and a frame together; an open inspector with
nothing new 0.3 us per turn; a refresh of its panel after the app
changed (the open tree rows and the Styles tab) 0.4 ms, at most ten
times a second; `DOM.getDocument` of the whole tree 4.6 ms (5 us per
node: attributes, box and source position; ask for a depth instead).

### 8.2.1 Remote devices: profiling and inspecting a phone from the desktop (2026-12-02)

Guide: docs/guide/inspecting.md, "Remote devices".

**The decision (the user's).** An app that runs on a phone (iOS, Android)
is profiled and inspected on the Mac or PC, in a desktop renderfi app
with the same profiler and inspector UIs as in the app, at full size. The
transport is USB port forwarding (`adb forward`; `iproxy` over `usbmuxd`
on iOS) and the local network (Wi-Fi) with a pairing code that the phone
shows. It is on in debug builds, and in release builds only with a Cargo
feature and `RF_INSPECT`. It is never in a shipped release by default.

**What was chosen, and why.**

- **One protocol.** The remote listener speaks the inspection protocol
  as it is. The profiler's data is one more domain (`Profiler.enable`,
  `Profiler.data`). So `rf-inspect`, `rf-inspect-ui` and every client work
  on a phone with no second code path.
- **The viewer is `rf-inspect-ui`**, the inspector in its own program,
  which already shows an app in another process. It got `--connect
  HOST:PORT` and the profiler as a panel under the app's picture. No new
  app.
- **The seam for the inspector** was there: `rf_inspector::Link` (the
  agent in the same process, or the socket).
- **The seam for the profiler** is the collector. The profiler's model
  reads a `rf_trace::Collector`; a collector is now either *local* (it
  reads the rings of this process) or *remote* (`Collector::remote`,
  `feed`: it applies the packets of a stream). Both run the same code per
  record, so the viewer shows the same frames, zones, counters and GPU
  work. `Profiler::set_remote` swaps the collector and stops the viewer
  from turning the tracing of its own process on.
- **The stream** (`rf_trace::stream`). A `Sender` reads the rings as a
  collector does, with cursors of its own, turns ticks into nanoseconds
  on the device, and writes lane blocks: the lane's id, kind and name,
  then records with LEB128 numbers, times as differences to the record
  before. A record is 6 to 7 bytes on average (24 in the ring; measured
  with three zones, a counter and a frame mark per frame). Each block stands
  alone, so a dropped packet breaks nothing after it. Names go beside the
  packet as JSON (`names`, `firstName`), counted per subscriber when an
  event is really sent, so they are never in a dropped packet. No
  general compression: no crate from crates.io, and deflate would cost
  more CPU on the phone than the bytes are worth.
- **Rate and backpressure.** The server polls the sender each turn of
  the app's loop and sends at most one event per `interval` (100 ms). A
  subscriber has a ring of packets with a byte limit (4 MiB) on the
  device. The writer thread of a connection counts the bytes that wait
  for the socket; over 256 KiB the server sends nothing more to that
  connection and the packets wait in the ring, the oldest go first, and
  the count of dropped records is in the next event. The UI thread never
  blocks on a socket.
- **No client, no work.** `rf_trace::hold()` keeps tracing on while a
  guard lives (a count beside the old switch, so the profiler in the app
  and a subscriber do not turn each other off). The server has a sender
  only while a connection is subscribed.
- **Discovery.** USB: a fixed port (47815, `RF_INSPECT_PORT`). The local
  network: the address by hand. DNS-SD needs multicast sockets, a
  responder and (iOS) an entitlement and `NSBonjourServices`: later.
- **Security.** The listener is a second listener of the server, bound
  to one address: 127.0.0.1 of the device (`remote`, for USB) or one
  interface (`lan`). On `lan` a peer must have a private, link-local or
  loopback address. A remote connection attaches only with a proof of
  the pairing code: `Inspector.pair` swaps two 16 byte nonces, then
  `Inspector.attach` has HMAC-SHA256(code, "client", nonces), compared in
  constant time, and the answer has HMAC-SHA256(code, "server", nonces)
  and a session token XORed with HMAC-SHA256(code, "session", nonces).
  The code is six digits, works once, and is never sent. Five wrong
  proofs make a new code and a lockout of 30 seconds that doubles (at
  most 15 minutes). SHA-256 and HMAC are written here (`rf_inspect::pair`,
  checked against the test vectors of FIPS 180-4 and RFC 4231).
- **No TLS in this step.** TLS needs a crypto stack (no crates.io) or
  the system's (three different ones). Without it, a six digit code
  cannot stand against somebody who records the pairing: they try every
  code offline. The guide says so, and says to use USB. The next step is
  a key agreement (X25519) with the code as a short authentication
  string, then an AEAD over the lines.
- **Build rules.** The listener and the server side of the pairing are
  compiled only with `cfg(any(debug_assertions, feature = "remote"))` in
  rf-inspect (`rf_inspect::REMOTE_BUILT`); rf-app's feature
  `remote-inspect` turns it on for release builds. At run time it needs
  `RF_INSPECT=remote` or `lan` as well. A release build without the
  feature has no such code. Measured (2026-12-02): the modeler's release
  binary is 46 KiB larger with the feature; the slim builds (no tools)
  are 1.1 KiB larger than before, which is the text of the three
  variables in the environment table and `rf_trace::hold`. Run for real on the desktop: the release
  modeler on the headless platform with `RF_INSPECT=remote` opens
  nothing without the feature; with it, `rf-inspect --connect` is
  refused with a wrong code, pairs with the code of the log, and
  `profile` reads the trace over the kept session.
- **The banner.** rf-app shows the address and the code in a small
  overlay UI of its own (an add-in, as the tools) while no remote client
  is attached, and writes them to the platform log.
- **Platform limits.** iOS: the local network permission prompt for
  `lan` (`NSLocalNetworkUsageDescription`); USB needs nothing. Android:
  `INTERNET`; the cleartext policy does not apply to native sockets.
  `RF_*` variables reach an app on both (the build scripts pass them).
  The app's picture in the remote inspector needs the CPU renderer in
  the phone's build.

**Where it is.** `rf-trace/src/stream.rs` (the packet, `Sender`),
`rf-trace/src/collect.rs` (`Collector::remote`, `feed`; one `apply` for
local and remote lanes), `rf-inspect/src/server.rs` (`ProfileSub`: the
subscriber's ring and rate), `rf-inspect/src/remote.rs` (the listener and
`pair_request`, a child module compiled only when built),
`rf-inspect/src/pair.rs` (SHA-256, HMAC, the proofs, the state machine of
codes, locks and sessions), `rf-inspect/src/client.rs`
(`connect_remote`, `connect_device` with the session file),
`rf-app/src/tools.rs` (`remote_options`, `PairingBanner`, `pairing`),
`rf-inspector/src/remote.rs` (`with_client`, `extra_pane`),
`tools/rf-inspect-ui/src/lib.rs` (`Viewer`), `tools/rf-inspect`
(`--connect`, `profile`). Tests: `rf-trace/tests/stream.rs`,
`rf-profiler/tests/remote.rs`, `rf-inspect/tests/profiler_stream.rs` and
`remote.rs`, `rf-app/tests/remote_inspect.rs`,
`tools/rf-inspect-ui/tests/viewer.rs`, `tools/rf-inspect/tests/remote.rs`.

**Not done** (in the guide's list too): discovery, TLS, Perfetto export
from the stream, the memory tab of the remote profiler. Nothing of this
was run on a phone: the mobile Rust targets are not on the build
machine, and there is no device. The banner's place (56 pixels from the
top, to stay clear of a status bar) is a guess until it is seen on one.

**The app dials the desktop tool (2026-12-03, the user's decision).** USB
worked on a phone; Wi-Fi with the app listening needed the phone's
address and the code typed by hand, and an open port on the phone. So
for Wi-Fi the connection goes the other way:

- `rf-inspect-ui --listen [PORT]` (and `rf-inspect --listen`) listens on
  every IPv4 address of the computer, port 47816
  (`rf_inspect::pair::LISTEN_PORT`), makes a new key (16 random bytes as
  hex), prints the computer's address in the local network and one line
  `RF_INSPECT=connect RF_INSPECT_HOST=... RF_INSPECT_KEY=...` that the
  scripts read. `rf_inspect::AppListener` takes the connections; each
  one is checked on a thread of its own with a 5 second limit, so a
  stray peer holds up nothing. Only peers of the local network.
- The app (`RF_INSPECT=connect`, `ServerOptions::connect`) has a thread
  that dials, and hands the socket to the server as one more connection
  (the same reader and writer threads as an accepted one). Its first
  lines are the pairing of the remote listener with the key in place of
  the code (`pair::Pending::keyed`, `check_keyed`): the desktop tool
  proves first, the app checks, then the app proves. Same labels, same
  HMAC, the key is never sent. No session token (the key works again on
  the next dial) and no lock (128 bits cannot be guessed). After the
  connection ends the thread dials again: 0.5 s, doubling to 30 s,
  back to 0.5 s after a connection that attached. No listening port on
  the phone.
- Why not keep only `lan`: the phone's address changes, iOS suspends
  apps, and typing a code on each start is the work the user did not
  want. Why the key and not a code: nothing is typed, so it can be long,
  and a recorded exchange cannot be tried offline as six digits can.
  The traffic is still plain text.
- The app dials only addresses of the device and of the local network,
  and errors are for a person (refused: start the tool; no answer: same
  Wi-Fi and the firewall, macOS asks once; no route: on iOS the local
  network permission). They are in the banner while no desktop tool is
  attached, and in the log. The desktop tool prints why it refused a
  peer (`wrong key`, with the app's name from `Inspector.pair`).
- Several apps dial one tool: `rf_inspect_ui::Hub` keeps a viewer per
  app and shows one (Ctrl+Tab). The same app from the same address takes
  its old viewer's place, since an app dials one connection at a time.
- Android over USB works the same way with `adb reverse` and
  `RF_INSPECT_HOST=127.0.0.1:47816`. The variables reach the app through
  `debug.renderfi.env`, which holds at most 91 bytes; rf-platform now
  also reads `debug.renderfi.env2`, and `build_android.sh` puts what does
  not fit there. iOS: `build_ios.sh` writes `NSLocalNetworkUsageDescription`
  for `connect` too.
- Scripts: `remote_ios.sh --wifi`, `remote_android.sh --wifi` and
  `--reverse` (with twins) start `rf-inspect-ui --listen`, read its line,
  and start the app with the variables.
- Where: `rf-inspect/src/listen.rs`, `remote.rs` (`start_dial`,
  `dial_loop`, `dialed_request`), `server.rs` (`open_conn`, `Connect`,
  `Dialing`), `client.rs` (`attach_dialed`, `prove`), `rf-app/src/tools.rs`
  (`connect_options`, `follow_dialing`, `dialing`). Tests:
  `rf-inspect/tests/dial.rs` (right and wrong key, nothing listens,
  dialing again after a restart, several apps, the key not on the wire,
  checked on the bytes of a relay), `tools/rf-inspect-ui/tests/hub.rs`.
  Not run on a phone or over a real Wi-Fi.

### 8.3 Against other toolkits (`bench/`)

`bench/` has seven scenarios (hello, a 10,000-row list, a 50-field form,
live charts, a 100,000-line editor, 500 moving cards with shadows, an
app shell of about 1,000 elements), each written once for renderfi,
Electron, Flutter, Qt Quick, Slint and egui. `bench/run.py` measures
them from outside the process: start to first frame, memory, idle CPU
and wake-ups, frame times and size. The method and the fairness rules
are in `bench/README.md`; `bench/renderfi-only` is the headless set for
regressions (`bench/compare.py` fails on a 10 % step).

First result, 2026-11-27, AMD Ryzen AI Max+ 395 (Radeon 8060S), Linux,
Hyprland on Wayland, vsync off (`bench/results/2026-11-27-ryzen-ai-max-395.md`;
Flutter was not installed):

- renderfi uses the least memory (hello: 43 MB resident on Vulkan, 21 MB
  on the CPU renderer; egui 111 MB, Slint 135 MB, Qt Quick 201 MB,
  Electron 717 MB) and ships the smallest file (7.2 MB).
- Typing in 100,000 lines costs 0.21 ms per key; egui, Qt Quick and
  Electron need 41 to 99 ms, Slint 1.9 s. Idle is zero CPU.
- 500 moving cards with shadows: 0.70 ms per frame (egui 1.5 ms,
  Electron 3.7 ms, Qt Quick 5 ms).
- Start: 32 to 49 ms with only the Radeon Vulkan driver installed, but
  190 to 210 ms as the machine was: the Vulkan loader also loaded the
  installed NVIDIA driver (about 150 ms). Slint (66 to 116 ms) and Qt
  Quick (118 to 128 ms) started faster then.
  **Since then** (`docs/perf-log.md`): renderfi does not load the Vulkan
  drivers of GPU makers with no device on the PCI bus
  (`rf-vulkan/src/drivers.rs`), does not measure the trace clock at the
  start and does not copy its fonts. As the machine is, from the start
  of the process to the first frame: hello 24 ms (it was 193 ms), the
  app shell of about 1,000 elements 32 ms (it was 196 ms).
  `RF_STARTUP_TRACE=1` prints where the time goes: of hello's 24 ms the
  Vulkan driver takes 17 ms, the window system and the window 3 ms, the
  first frame 1.6 ms and the whole UI (fonts, styles, markup, layout)
  0.4 ms.
- Live charts are a loss: 0.92 ms per frame for 4 charts of 200 points,
  egui 0.17 ms. Each canvas drawing is rebuilt per sample.

## 9. Milestones

**Done:**

1. **Foundation**
   - spec and generator, C ABI, reflection, threading
   - flexbox, text, the fatmap backend, headless PNG
2. **Markup, CSS and data**
   - HTML-subset markup, the CSS cascade, themes and languages
   - SVG, transitions and `@keyframes`, golden tests
   - data bindings, keyed and virtual lists, the immediate-style builder
3. **Interaction and native rendering**
   - Wayland and X11 windows, clipboard and IME
   - drag and drop in and out, clipboard formats (HTML, PNG, file
     lists), the primary selection, several windows, popups
   - the Vulkan backend
   - input: hover, focus, Tab, keys, drag, double-click, dismiss
   - text fields, rich text, `box-shadow`
   - block flow and Grid, pixel snapping
   - accessibility tree, debug overlay, the AT-SPI2 screen reader bridge
     (Linux, `rf-access` on our own D-Bus client `rf-dbus`)
   - docking, the widget pack (select, menus, checkbox, toggle, slider,
     number field, colour picker, tooltip, time ruler, tree-view), dialogs
     (modal on core focus scopes, `confirm`, `prompt`, stacking), toasts,
     combo-box, date-picker and time-picker (calendar math in plain Rust,
     English and German language tables)
   - the second widget pack: toolbar (roving focus, exclusive groups, an
     overflow menu, tooltips at the side of vertical ones), tabs (scroll
     arrows, a sliding indicator, closable), accordion (bodies slide with
     `height: auto` transitions), radio groups and segmented controls,
     progress and spinner, breadcrumbs (collapse into a menu), search
     field (debounced) and password field. They share one roving focus
     helper, one fitting helper for bars with an overflow button, the
     popup list of menus, and the tooltip code.
   - the app kit: undo and redo (the modeler's panels, timeline keys and
     outliner), form validation with `:user-invalid`, numbers and dates
     per language (§2.4.5)
   - C, Rust, Python and C++ bindings generated from the spec

4. **Since then** (to 2026-11-30): D3D12, Metal and WebGPU on the shared
   GPU code; the web as a platform and the website with live demos
   (§6.1.2); the UIA and NSAccessibility bridges; signals, observers and
   the local data store; the AngelScript and QuickJS script hosts with a
   shared live editor (§2.4); plugins (§3.1); the developer tools with
   animation, data binding and console panels (§8.2); touch and pens
   (§2.4.2); `matchMedia` (§2.4.1.0.1); the terminal widget (§2.12); the
   CSS waves A to D (anchor positioning, subgrid, writing modes,
   scroll-driven animations, masks, `border-image` and more; the counts
   are in docs/parity.md); the CPU renderer as an opt-in feature (§10).

**Next:** iOS and Android are on hold. Video has its first phase (§2.13).
Printing and the hard, rare
CSS (masonry, Indic shaping, upright CJK in vertical text) are open; the
list is in ROADMAP.md. The items below are the older plan, kept for its
reasons; most of it is done.

5. **Data-heavy widgets**: the reflection-generated inspector, timeline
   and curve editor. The virtualized tree (`tree-view`, the modeler's
   outliner) is done.
   The data grid (`data-grid`, a native widget that paints its cells; see
   docs/guide/data-grid.md) is done too.
   The inspector is done as well: `property-grid` (docs/guide/widgets.md)
   shows a `PropertySchema` (categories with typed fields; built in code,
   from C with `rfSetPropertySchema`, or made from a node type's
   reflection data, where properties carry an optional category). Its
   editors are the rf-widgets widgets. Rows are empty nodes until they come
   into view, so 500 fields build in about 0.2 ms. The grid never changes
   app objects: it sends change events in two steps (a live preview while
   dragging, one commit at the end), so the app owns undo. The modeler's
   Properties panel is a property grid.
6. **Platforms**:
   - D3D12 (Windows) and Metal (macOS, iOS) on the shared `rf-render::gpu`
     code; Android with Vulkan
   - accessibility bridges (UIA, NSAccessibility; AT-SPI is done)
   - more platform layers
7. **Scripting**: the script host interface, a first runtime (WebAssembly is
   the strongest candidate), and part of the modeler rebuilt from scripts.
8. **Developer tools** (like a browser's devtools, built with renderfi and
   opened from any app). **Done** (section 8.2): modes, source positions,
   the protocol with `rf-inspect`, and the inspector with elements,
   styles with live edits, computed values, box model, accessibility and
   properties; the layout editor on top (selection and handles, drag and
   drop, a palette, write-back into files with a diff and undo, save as
   component). Open: animation and data-binding panels, a console. Real time: the panels follow the running app
   live — tree changes, property and style changes, animations and
   :hover/:active states show as they happen, and edits apply at once.
   They subscribe to the engine's change tracking (node dirty bits,
   layout and paint versions), so only what changed is refreshed and
   inspecting a big tree stays cheap.
   - **Elements:** the live node tree (tree-view), with hover-to-highlight
     and pick-an-element, and edits to properties in place (reflection).
   - **Styles:** the matched CSS rules per node in cascade order, with
     overridden declarations crossed out, computed values, `var()` values,
     and live editing of rules and of the stylesheet slots.
   - **Box model:** margin, border, padding and content, with layout
     sizes.
   - **Accessibility:** the accessibility tree.
   - **Other panels:** animations and transitions (scrub and slow down),
     data bindings and the data store, a console for warnings, and the
     profiler (rf-profiler) as one tab.
   - **Remote:** inspecting an app in another process over a socket.

Measured on the modeler (164–196 nodes, release, Ryzen + Radeon 8060S):

| Operation | Time |
|---|---|
| Full restyle + relayout | about 0.23 ms (the markup modeler with 721 nodes: 1.2 ms; a resize 0.05 ms) |
| Hover move | about 0.01 ms |
| Dock tab drag | about 0.1 ms per move |
| GPU frame | about 0.1 ms (one draw call) |
| GPU frame with the four 3D views drawn again (4x MSAA) | about 0.22 ms at 1600 x 1000, 0.6 ms at 3200 x 2000 |
| The four 3D views on the CPU (soft3d, 4x MSAA) | about 5.6 ms at 1600 x 1000, 19 ms at 3200 x 2000 |
| Scrolling a 100k-row virtual list | about 0.02 ms per step (virtual_bench) |
| Idle | zero work |

`tree-view` with 100,000 items ten levels deep, all open (a 400x800
view, 50 row nodes; `cargo run --release -p rf-widgets --example
tree_bench`; each step includes the update and a new display list):

Rows can come from a template (`tree-template`: any markup and widgets
with `{item.field}` bindings, under resizable, sortable `tree-columns`).
A row node is built once and has its own data scope; showing another item
in it is `set_data` for the fields that differ, the same binding as
`repeat`. Edits of bound properties are written back to the item's fields
(the view compares the properties with what it set) and reported with
`on-edit`. With four widgets per row (1350 nodes in all) a wheel step
takes about 0.24 ms, a jump 0.7 ms, a click to select 0.18 ms.

| Operation | Time |
|---|---|
| First frame (flatten 100k items, build rows) | about 1.6 ms |
| Wheel scroll step (60 px) | about 0.06 ms |
| Jump to any scroll position | about 0.25 ms |
| Click to select | about 0.06 ms (a click on a plain box: 0.02 ms) |
| Up / Down key | about 0.05 ms |
| Collapse or expand an item with 90,000 rows inside | about 0.5 ms |
| Filter on or off | about 0.5 ms |
| A frame of a touchpad fling (3000 px/s, 60 Hz, until it rests) | about 0.023 ms average, 0.09 ms worst (template rows: 0.066, 0.35) |

The modeler's outliner with all 10,107 rows open, flung with a touchpad
(`--example modeler_markup`): about 0.05 ms per frame on average, 0.19 ms
at worst (a frame where rows come into view and are laid out); the
others do no style or layout work.

## 10. Build notes

- **The CPU renderer is opt-in** (decided 2026-11-30, by the user): the
  feature `cpu-renderer` of renderfi, rf-render, rf-app, rf-capi and the
  apps is off by default on every target. A default build has the GPU
  renderers only and builds no C code. Tests turn the feature on through
  their dev-dependencies (rf-testkit's default feature, or a crate's own
  dev-dependency on itself with the feature), so `cargo test --workspace`
  draws CPU pictures as before. A machine with no usable GPU gets a clear
  error from rf-app unless the app was built with the feature.
- `sh scripts/bootstrap.sh` (on Windows `scripts\bootstrap.cmd` in cmd, or `scripts\bootstrap.ps1` in PowerShell) clones fatmap into `third_party/fatmap` at the commit pinned in `third_party/fatmap.lock`. To update fatmap, change the lock file and run it again.
- `fatmap-sys` compiles fatmap with `$CC` (default `cc`) and archives it with
  `$AR`. For the Rust MSVC targets it drives `clang-cl` with `llvm-lib`
  when there is one (on `PATH`, or the one of Visual Studio), else `cl`
  with `lib`, and says so in one line (see `docs/platforms/windows.md`).
  `RF_BUILD_VERBOSE=1` prints the compiler and its flags.
- `RF_CHECK_ONLY=1` makes `fatmap-sys` skip the C build and give nothing to
  link: for `cargo check` and `cargo clippy` of a target that this machine
  has no C compiler for. `scripts/check_windows.sh` uses it to type-check
  the Windows code from Linux or macOS.
  Apple clang on macOS (arm64 and x86_64) is the GNU style.
  `scripts/check-apple.sh` does the same for the macOS code.
- macOS: see `docs/platforms/macos.md`. Windows: see
  `docs/platforms/windows.md`.
- `scripts/build_c_example.sh` and `scripts/build_cpp_example.sh` build and run
  the C and C++ examples against `librenderfi_c.a`; `examples/python/hello.py`
  uses the generated Python binding.
- `scripts/check_features.sh` builds the important feature combinations
  (section 6.5); run it before a release. `scripts/check_features.sh size`
  also builds the size table of docs/guide/slim-builds.md.
- `scripts/compile_shaders.sh` rebuilds the SPIR-V after a shader change (the
  `.spv` files are checked in). After a change to `shaders/ui.vert` or
  `shaders/ui.frag` also run `cargo run -p rf-shadergen`: it makes the HLSL,
  MSL and WGSL UI shaders from them (`cargo test -p rf-shadergen` fails
  when they are not current).
- Vulkan tests with the validation layer and its synchronization checks:
  `RF_VULKAN_VALIDATION=1 VK_LAYER_VALIDATE_SYNC=1
  VK_LAYER_SYNCVAL_SHADER_ACCESSES_HEURISTIC=1 cargo test --release -p rf-vulkan`.
  The last variable makes the layer also check what shaders read (render
  targets are read by the UI shader); it is off by default.
