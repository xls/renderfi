# C, C++, Python and the binding rules

renderfi has a stable C ABI in the style of Vulkan: `sType`/`pNext` structs, create infos, handles, result codes and versioning.
The header, the Rust FFI types, the C++ wrapper, the Python module and the JSON schema are all **generated** from one file, `spec/renderfi.rfspec`.
Nothing is written by hand twice, so a language binding cannot drift from the library.

| file | what |
|---|---|
| `spec/renderfi.rfspec` | the single source of truth: types, functions, thread rules, built-in node types and properties |
| `include/renderfi/renderfi.h` | the C header |
| `include/renderfi/renderfi.hpp` | a C++17 header-only wrapper |
| `bindings/python/renderfi.py` | a `ctypes` module with the exact C signatures, and objects over it (`rf.Context`, `rf.Node`) |
| `examples/swift/Sources/RenderFi/RenderFi.swift` | a Swift wrapper: enums, `Node`, `throws`, closures for callbacks |
| `spec/renderfi.abi` | the ABI manifest: every struct size and offset, enum value and signature (checked in CI) |
| `docs/api.json` | the schema as data, for tools and AI. The library serves the same text: `rfGetSchemaJson` |
| `crates/rf-capi` | the library (`librenderfi_c.a`, `librenderfi_c.so`). Signatures are checked against the spec at compile time |

Rebuild everything after a spec change with `cargo run -p rf-gen`. `cargo run -p rf-gen -- --check` fails if a generated file is stale.

Build the library: `cargo build --release -p rf-capi`. The scripts `scripts/build_c_example.sh`, `scripts/build_cpp_example.sh` and `scripts/check_guide.sh` build and run the examples. On Windows they are `scripts\build_c_example.cmd` and so on (`.cmd` for cmd.exe, `.ps1` for PowerShell; see [scripts/README.md](../../scripts/README.md)).

## What the C API can do

The C API is the same engine through a generic interface. It is for apps in other languages, for tools, and for embedding.

| group | functions |
|---|---|
| context | `rfCreateContext`, `rfDestroyContext`, `rfGetApiVersion`, `rfGetSchemaJson` |
| loaders | `rfGetProcAddress` (any function by name), `rfEnumerateExtensions` (none yet) |
| names | `rfIntern`, `rfGetAtomName` (atoms are interned strings: types and properties are named by atoms) |
| reflection | `rfEnumerateTypes`, `rfFindType`, `rfGetTypeInfo`, `rfGetPropertyInfo`, `rfGetEventInfo` (the events a type sends, with their handler property and payload) |
| tree | `rfCreateNode` (a node with its parent, id, classes, CSS, text and properties in one call), `rfDestroyNode`, `rfAppendChild`, `rfInsertChild`, `rfDetachNode`, `rfSetRoot` |
| tree reads | `rfGetRoot`, `rfGetParent`, `rfGetFirstChild`, `rfGetLastChild`, `rfGetNextSibling`, `rfGetPreviousSibling`, `rfGetChildCount`, `rfGetChildren`, `rfGetNodeType`, `rfGetNodeById`, `rfQuerySelector`, `rfQuerySelectorAll`, `rfHitTest`, `rfGetNodeBox`, `rfGetComputedValue`, `rfGetText`, `rfGetTextContent` |
| batches | `rfApplyCommands`: many creates, moves, property and style changes in one call |
| bulk set | `rfSetStyle` (CSS declarations of a node), `rfSetProperties` (many typed properties of a node), `RfNodeCreateInfo` for `rfCreateNode` |
| node life-cycle | `rfSetNodeUserData`, `rfGetNodeUserData`, `rfSetNodesDestroyedCallback` (for script hosts) |
| properties | `rfSetProperty` (a null-typed value resets it), `rfGetProperty` |
| markup and style | `rfLoadMarkup`, `rfSetStylesheet`, `rfSetLanguageText`, `rfAddSvg` |
| files ([assets](assets.md#c-and-c)) | `rfSetAssetBundle` (an archive from `rf-bundle pack`, also as a C array), `rfSetAssetDirectory`, `rfLoadMarkupFile`, `rfSetStylesheetFile`, `rfLoadLanguageFile`, `rfAssetsPending`; `RF_ACTION_LOAD` / `RF_ACTION_ERROR` actions |
| signals ([state](state.md)) | `rfWriteSignals` (set, record, list, splice, move, patch, computed: one function with `RfSignalWrite`), `rfGetSignal`, `rfBindProperty`, `rfCreateWatch`, `rfDestroyWatch`, `rfNextSignalChange`, `rfDumpSignals` |
| property schemas | `rfSetPropertySchema`: describe an app object (an array of `RfPropertyField`) for `<property-grid schema="name"/>` |
| pictures | `rfSetImage`, `rfLoadImage` (PNG, JPEG, BMP, ICO, TGA, QOI, PSD, HDR, DDS), `rfSetDrawing` |
| render targets | `rfCreateTarget`, `rfResizeTarget`, `rfDestroyTarget`, `rfRenderNodeToTarget` |
| your own types | `rfRegisterType` (a widget type for markup, with new properties and defaults) |
| frames | `rfUpdate`, `rfGetLayout`, `rfRenderToImage` |
| input | `rfInput`, `rfNextAction`, `rfFocus`, `rfGetImeArea`, `rfAcceptDrop`, `rfSetPointerCapture`; the gestures come as actions (`RF_ACTION_PAN` ..., `RfAction.vx` and `vy`), pinches as `RF_INPUT_PINCH_BEGIN`, `RF_INPUT_PINCH`, `RF_INPUT_PINCH_END` |
| motion values | `rfSetMotion` (`RfMotionInfo`: a spring, a decay, a snap or a jump of a node's offset, scale, turn or opacity), `rfGetMotionValue` |
| debugging | `rfDumpTree`, `rfDumpAccessibility`, `rfDumpRegions`, `rfSetRegionProperty`, `rfSetDebugOverlay`, `rfGetLastError` |
| threads | `rfBeginTransaction`, `rfCommitTransaction` |
| apps and windows ([below](#a-windowed-app-from-c-c-python-and-swift)) | `rfCreateApp`, `rfDestroyApp`, `rfCreateWindow`, `rfDestroyWindow`, `rfGetWindowState`, `rfSetWindowTitle`, `rfSetWindowSize`, `rfSetWindowMinSize`, `rfSetWindowPosition`, `rfSetWindowVisible`, `rfFocusWindow`, `rfSetWindowFullscreen`, `rfSetWindowMaterial` |
| the run loop | `rfRun` (a callback per turn), `rfPollEvents` and `rfRenderWindow` (for hosts with their own loop), `rfWakeApp`, `rfQuit`, `rfNextAppEvent` |
| widgets | `rfEnableWidgets`: rf-widgets (button, select, slider, menus, tree-view, property-grid, dock, dialogs, code-editor...) in a context, with the look Rust apps get (the default skin: theme colors, the dock's tabs and drag preview). `rfSetSkin` (default, harbor, mono, slate, platform), `rfSetSkinCss`, `rfSetSkinScheme` (dark, light) |
| tree-view | `rfTreeClear`, `rfTreeAddItem`, `rfTreeRemoveItem`, `rfTreeSetItem` (label, icon, kind, expanded, lazy, selected, active, data, toggleN, or a field for `{item.x}`), `rfTreeGetEvent` (`RfTreeEvent`: what the last tree action was about), `rfTreeGetSelection`, `rfTreeGetMovedItems`, `rfTreeApplyMove`, `rfTreeSetSort` (sort by `label` or a field and keep the order; a click on a `tree-column` with a `sort` key does it too) |
| services | `rfSetClipboardText`, `rfRequestClipboardText`, `rfSetClipboardKeys`, `rfShowFileDialog`, `rfOpenUrl` |
| docking | `rfDockAttach` (a `<dock>` from markup becomes live), `rfDockSaveLayout`, `rfDockRestoreLayout`, `rfDockMovePanel` (also adds a new panel), `rfDockRemovePanel`, `rfDockActivatePanel`, `rfDockToggleMaximize` |
| property grid | `rfPropertyGridSetValues`, `rfPropertyGridNextEvent` (`RfPropertyEvent`), `rfPropertyGridPaste`; `RfPropertyField.editor` makes any node type the editor of a field |
| data grid | `rfDataGridSetData`, `rfDataGridSetCell`, `rfDataGridGetCell`, `rfDataGridGetDataRow`, `rfDataGridNextEvent`, `rfDataGridGetSelection`, `rfDataGridPaste` |
| menus, toasts | `rfOpenContextMenu`, `rfShowToast`, `rfDismissToast`; menu items with `shortcut` are the keyboard shortcuts |
| undo | `rfUndoPush` (a callback that makes and takes back a change), `rfUndo`, `rfRedo`, `rfUndoSeal`, `rfUndoBeginGroup`, `rfUndoEndGroup`, `rfUndoSetClean`, `rfUndoClear`, `rfUndoGetState` |
| 3D in targets | `rfCreateMesh`, `rfDestroyMesh`, `rfSetTargetScene` (the built-in 3D pipeline, on the GPU or the CPU), `rfSetTargetRenderer` (your own GPU code gets `RfTargetPass` with the native handles), `rfMarkTargetDirty` |
| plugins | `rfCreateOwner`, `rfSetCurrentOwner`, `rfDestroyOwner`, `rfBeginOwnerReload`, `rfEndOwnerReload`, `rfSetOwnerBudget`, `rfWidgetFail`, `rfReportDiagnostic`, `rfNextDiagnostic` ([below](#plugins-owners-diagnostics-and-hot-reload)) |
| timers, languages | `rfSetTimer`, `rfCancelTimer` (`RF_ACTION_TIMER` actions), `rfUseLanguage` |

What it does **not** have yet (docs/reviews/2026-11-28-c-api-audit.md has the full list):

- The node graph ([node-graph.md](node-graph.md)) is nodes and properties, which the general functions reach; `rfNodeGraphSetView`, `rfNodeGraphGetView` and `rfNodeGraphConvertPoint` reach its view (the feature `node-graph`; `rfEnableWidgets` installs its types).
- Reading render target pixels back (GPU picking), textures in 3D scenes, dragging out to other apps, and the inspector switch for C apps.
- Classes have no function of their own: `rfSetProperty(ctx, node, atom("class"), "a b")`.

### Plugins: owners, diagnostics and hot reload

For hosts that run code they cannot trust to be right, such as the script plugins of an editor. Each costs nothing while it is not used.

- **Owners.** `rfCreateOwner` makes one per plugin. While it is current (`rfSetCurrentOwner`, allowed inside callbacks), what the plugin registers belongs to it: nodes and everything inside them (dock panels, menu items with their shortcuts), types, components, stylesheets, property schemas, images, drawings, render targets, meshes and timers. `rfDestroyOwner` removes it all.
- **Hot reload.** `rfBeginOwnerReload`, run the new code, `rfEndOwnerReload`: what the new code registers again under the same name stays in place (a type keeps its id, and its nodes keep their instances and get the new callbacks); the rest is removed. Nodes are kept: find them again with `rfGetNodeById`.
- **Errors.** In a callback, `rfWidgetFail` stops a failed widget (it draws nothing until its type is registered again) and adds an error diagnostic. `rfReportDiagnostic` adds a host's own (a script error with file and line). Read them with `rfNextDiagnostic`.
- **Time budget.** `rfSetOwnerBudget`: a callback into the owner's widget types that takes longer adds a warning diagnostic.
- **Native plugins.** `rfInstallPlugin` (linked in) and `rfLoadPlugins` (a folder of `*.rfplugin` manifests and their libraries) make an owner per plugin and run its entry; `rfReloadPlugin` and `rfUnloadPlugin` use the owner. Plugins add providers (`rfAddTextProvider`, `rfAddImageProvider`) and functions (`rfRegisterFunction`, `rfEnumerateFunctions`, `rfFindFunction`). See [plugins.md](plugins.md).

Everything else is generic. Any node type and property in [markup](markup.md) and [CSS](css.md) works from C.

## Objects

C has no objects: its functions are `rfX` and take the handle first. Every other binding sorts the functions into **objects**. A browser does the same: `document`, `Element`, `window`, `Intl`, `localStorage`. So a web developer finds the API where they look for it in a browser. A completion list shows a short list of what fits.

The mark `group=<path>` in the spec gives the object of each function. rf-gen checks that every function has a group, and that no group has more than 30 methods. The method name is the C name without `rf` and without the group's words: `rfLoadPlugins` in `ui.engine.plugins` is `load`. The mark `as=` gives another name. `docs/api.json` has the `group` and the `method` of each function.

| group | in the bindings | what it holds | some methods |
|---|---|---|---|
| `ui` | `Context` (C++, Swift, Python), `Context@` (AngelScript) | the document (like `document`): load markup, the root, make and find nodes, frames, input, actions, timers, transactions, pictures | `loadMarkup`, `setRoot`, `createNode`, `getNodeById`, `querySelector`, `querySelectorAll`, `hitTest`, `update`, `input`, `nextAction`, `setTimer`, `renderToImage`, `enableWidgets` |
| `ui.data` | `ui.data` | signals (the data the markup shows), watches, live store queries | `write`, `get`, `createWatch`, `nextChange`, `dump`, `bindStoreQuery` |
| `ui.undo` | `ui.undo` | the undo stack | `push`, `undo`, `redo`, `beginGroup`, `endGroup`, `getState` |
| `ui.styles` | `ui.styles` | stylesheets, skins, the color scheme, the look of text (like `document.styleSheets`) | `set`, `setFile`, `setSkin`, `setSkinCss`, `setSkinScheme`, `setPreferredColorScheme` |
| `ui.assets` | `ui.assets` | files, images, SVGs, drawings, markup components, the image cache | `setBundle`, `setDirectory`, `pending`, `setImage`, `loadImage`, `addSvg`, `setDrawing`, `loadComponents` |
| `ui.targets` | `ui.targets` | render targets: images the app or a 3D scene draws into (like a canvas) | `create`, `resize`, `renderNode`, `createMesh`, `setScene`, `markDirty` |
| `ui.locale` | `ui.locale` | languages, the locale, formatting (like `Intl`) | `setLanguageText`, `useLanguage`, `set`, `format` |
| `ui.editing` | `ui.editing` | editable content (like `execCommand` and `Selection`) | `edit`, `getFormat`, `getSelection`, `setSelection` |
| `ui.motion` | `ui.motion` | motion values, transitions, view transitions (like the Web Animations API) | `set`, `getValue`, `finishTransitions`, `startViewTransition` |
| `ui.observers` | `ui.observers` | resize, intersection and mutation observers | `create`, `observe`, `unobserve`, `disconnect`, `nextEntry` |
| `ui.router` | `ui.router` | the URL and the route (like `location` and `history`) | `navigate`, `getRoute` |
| `ui.net` | `ui.net` | requests, sockets, cancel groups (like `fetch`, `WebSocket`, `AbortController`) | `fetch`, `fetchGetBody`, `socketOpen`, `socketSend`, `createCancelGroup`, `cancel` |
| `ui.storage` | `ui.storage` | the key/value store of the app (like `localStorage`) | `open`, `getItem`, `setItem`, `removeItem`, `clear` |
| `ui.documents` | `ui.documents` | documents that are not trusted, in a sandbox (like an iframe) | `load`, `unload`, `get` |
| `ui.engine` | `ui.engine` | the engine under the document: only its parts below | |
| `ui.engine.types` | `ui.engine.types` | node types and reflection, atoms, the schema | `registerType`, `find`, `getInfo`, `getPropertyInfo`, `intern`, `getSchemaJson` |
| `ui.engine.plugins` | `ui.engine.plugins` | plugins, their functions, text and image providers | `install`, `load`, `unload`, `reload`, `enumerate`, `addTextProvider` |
| `ui.engine.scripts` | `ui.engine.scripts` | script hosts and script sections | `registerHost`, `reload`, `compile`, `getDiagnostics` |
| `ui.engine.owners` | `ui.engine.owners` | owners: what a plugin or a script registered, removed together, and hot reload | `create`, `destroy`, `setCurrent`, `beginReload`, `endReload` |
| `ui.tools` | `ui.tools` | developer tools: the inspector, checks, dumps, the debug overlay, the mode, diagnostics, the language server | `install`, `dumpTree`, `dumpAccessibility`, `setDebugOverlay`, `setMode`, `nextDiagnostic` |
| `node` | `Node` | one node (like `Element`): properties, style, layout, children, text, focus | `set`, `get`, `setStyle`, `layout`, `box`, `parent`, `children`, `appendChild`, `remove`, `querySelector`, `text`, `focus` |
| `node.scroll` | `node.scroll` | scrolling (like `element.scrollTo`) | `to`, `toIndex`, `intoView`, `virtualRange` |
| `node.tree` | `node.tree` | the model of a tree-view | `clear`, `addItem`, `setItem`, `getSelection` |
| `node.dataGrid` | `node.dataGrid` | the data of a data-grid | `setData`, `setCell`, `getCell`, `nextEvent` |
| `node.dock` | `node.dock` | the panels of a dock | `attach`, `movePanel`, `saveLayout`, `restoreLayout` |
| `node.codeEditor` | `node.codeEditor` | the text, language and language server of a code-editor | `setText`, `getText`, `setLanguage`, `setDiagnostics` |
| `node.propertyGrid` | `node.propertyGrid` | the values of a property-grid | `setValues`, `nextEvent`, `paste` |
| `node.nodeGraph` | `node.nodeGraph` | the view of a node-graph | `setView`, `getView`, `convertPoint` |
| `node.controls` | `node.controls` | context menus, toasts, drawers | `openContextMenu`, `dismissToast`, `setDrawerOpen` |
| `app` | `App` | the running app: the loop, windows, file dialogs, URLs | `createWindow`, `run`, `pollEvents`, `nextEvent`, `quit`, `showFileDialog`, `openUrl` |
| `window` | `Window` | a native window: size, place, title, the clipboard | `getState`, `setTitle`, `setSize`, `setFullscreen`, `setClipboardText` |
| `widget`, `children`, `textLayout`, `painter`, `access`, `inspect` | `Widget`, `Children`, `TextLayout`, `Painter`, `AccessBuilder`, `InspectBuilder` | what a native widget gets in its callbacks | `widget.requestRepaint`, `painter.rect`, `children.place` |
| `store`, `storeQuery` | `Store`, `StoreQuery` | a store of collections and its live queries | `write`, `apply`, `createQuery`, `getValue` |
| `library` | `rf::library`, `Library`, `library::` | the library: version, parts, extensions | `getApiVersion`, `getFeatures`, `getProcAddress` |
| `trace` | `rf::trace`, `Trace`, `trace::` | the profiler: zones, counters, frame marks | `begin`, `end`, `counter`, `frameMark`, `save` |

The same call in each language:

| C | C++ | Python | Swift | AngelScript |
|---|---|---|---|---|
| `rfSetStylesheet(ctx, "app", 3, css, n)` | `ui.styles.set("app", css)` | `ui.styles.set("app", css)` | `try ui.styles.set("app", css)` | `ui.styles.set("app", css)` |
| `rfLoadPlugins(ctx, &info, ...)` | `ui.engine.plugins.load(...)` | `ui.engine.plugins.load(info)` | `try ui.engine.plugins.load(...)` | (the host loads plugins) |
| `rfSetProperty(ctx, node, atom, &v)` | `node.set("text", rf::value("Hi"))` | `node.set("text", "Hi")` | `try node.set("text", "Hi")` | `node.set("text", Value("Hi"))` |
| `rfGetLayout(ctx, node, &r)` | `node.layout()` | `node.layout()` | `try node.layout()` | `node.layout()` |
| `rfTreeAddItem(ctx, tree, parent, ...)` | `node.tree().addItem(...)` | `node.tree.add_item(...)` | `try node.tree.addItem(...)` | `node.tree.addItem(...)` |
| `rfQuerySelector(ctx, 0, sel, n, &out)` | `ui.querySelector(sel)` | `ui.query_selector(sel)` | `try ui.querySelector(sel)` | `ui.querySelector(sel)` |
| `rfTraceBegin(id)` | `rf::trace::begin(id)` | `lib.rfTraceBegin(id)` | `Trace.begin(id)` | `trace::begin(id)` |

What each binding makes of a group:

- **A part of the context** (`ui.styles`) holds only the context handle. In C++ it is a member object (`UiStyles styles`). In Swift it is a computed property that gives a small struct. In Python it is an attribute made once. In AngelScript it is a property that gives the context handle as a type of its own. A call through a part costs what the C call costs.
- **A node** is the node handle and its context (`rf::Node`, `Node`). A method that gives back a node gives a `Node`. `ui.node(handle)` makes one from the handle in an action or a struct. A part of a node is a function in C++ (`node.tree()`) and a property in the other languages (`node.tree`). In AngelScript a `Node` is the handle alone, and its methods act on the context the host gave with `rfas::setContext`.
- **A function of a node group that is also a method of the document** has the mark `also=ui`: `ui.querySelector(sel)` searches the whole tree (node 0), `node.querySelector(sel)` below the node.
- **A handle the caller owns** (`App`, `Window`, `Store`) is a class that frees it. **A group without a handle** (`trace`, `library`) is a namespace of free functions.

## Rules of the API

Every function says which thread may call it:

| `thread=` | meaning |
|---|---|
| `free` | any thread, any time, never queued |
| `any` | any thread. Off the owner thread the call is queued and applied at the next `rfUpdate`, in order. The result is `RF_QUEUED` |
| `owner` | only the thread that created the context (for app and window functions: the app). Another thread gets `RF_ERROR_WRONG_THREAD` |

`rfBeginTransaction` and `rfCommitTransaction` group a thread's changes. They apply together, so no frame shows half a panel. A node handle is valid at once, even if its creation is queued.

Functions marked `read` in the spec (the header says `[thread: owner, read]`) change nothing: the tree reads, reflection, `rfGetProperty`, the dumps. Inspectors and test drivers can call them at any time on their thread.

**Re-entrancy.** While a callback of the engine runs (a native widget's callbacks, the destroy callback, a target renderer that runs on the owner thread), the engine is in use. The same holds while a window handles the events of its context or draws it:

| what the callback calls | result |
|---|---|
| functions marked `free` (`rfIntern`, reflection, tracing) | work |
| `rfSetNodeUserData`, `rfGetNodeUserData` | work |
| the `rfWidget*`, `rfPaint*`, `rfAccess*`, `rfInspect*`, `rfChildren*`, `rfTextLayout*` functions of the callback's handles | work |
| functions marked `any` (`rfSetProperty`, `rfCreateNode`, `rfApplyCommands`...) | queued for the next frame (`RF_QUEUED`) |
| other `owner` functions (`rfUpdate`, `rfInput`, tree reads...) | `RF_ERROR_BUSY` |
| `rfDestroyContext`, `rfDestroyApp`, `rfDestroyWindow` | never fail: see "Destroy inside a callback" |

The callbacks of the undo stack (`RfUndoFn`, and `RfUndoFreeFn` when a step is dropped) are different: the engine is not in use there, so they may change the tree and call every function. Only the `rfUndo*` functions of the same context return `RF_ERROR_BUSY`: the stack is in the middle of its own work.

**Destroy inside a callback.** A destroy call never frees an object that a library function on the call stack still uses. It marks the object, and the object is destroyed when that function returns:

| the call | from | the object is destroyed when |
|---|---|---|
| `rfDestroyContext` | a native widget callback, the destroy callback, a target renderer on the owner thread | the `rfUpdate`, `rfInput`, `rfRenderToImage`... that runs the callback returns; with a window: when the window is done with its events or its draw |
| `rfDestroyContext` | an undo callback or its free callback | the `rfUndoPush`, `rfUndo`, `rfRedo`, `rfUndoEndGroup` or `rfUndoClear` returns |
| `rfDestroyApp` | the frame callback of `rfRun` | `rfRun` returns. It returns right after the callback, whatever the callback returns |
| `rfDestroyApp`, `rfDestroyWindow` | an engine callback while the app hands out events or draws | the app is done with that step (`rfPollEvents`, `rfRenderWindow` or the turn of `rfRun`) |

Until then the handle is valid and works as before. After that it is dead, like after every destroy call: do not use it, and do not destroy it again. A second destroy call for the same object before that point does nothing. When nothing uses the object (the usual case: your code outside callbacks, and the frame callback for contexts and windows) the destroy happens at once.

Other threads are your part: before `rfDestroyContext` or `rfDestroyApp`, stop the threads that call into that context or app (also `rfWakeApp` and `rfQuit`). The library cannot check a handle that another thread frees at the same moment.

**After `RF_ERROR_INTERNAL`.** A panic in the library is a bug. It is caught at the boundary, and the function returns `RF_ERROR_INTERNAL`. The call leaves no lock behind: the "in use" marks of the context, the app and the undo stack are taken off, a window or a native widget that was taken out for the call is put back, and the handles stay valid. The frame that failed may be missing or wrong; the next call starts clean. You can go on, or destroy the objects and stop.

Result codes: `RF_SUCCESS` 0, `RF_INCOMPLETE` 1, `RF_QUEUED` 2, `RF_EMPTY` 3 (no more actions, or no such node) are not errors. Negative values are errors:

| code | meaning |
|---|---|
| `RF_ERROR_INVALID_ARGUMENT` | a null pointer, or a value out of range |
| `RF_ERROR_INVALID_HANDLE` | a context or node that is invalid or destroyed |
| `RF_ERROR_WRONG_THREAD` | an `owner` function from another thread |
| `RF_ERROR_UNKNOWN_TYPE`, `RF_ERROR_UNKNOWN_PROPERTY` | a name that does not exist |
| `RF_ERROR_TYPE_MISMATCH` | the value does not fit the property |
| `RF_ERROR_INCOMPATIBLE_VERSION` | the API version is not supported |
| `RF_ERROR_IO` | a file could not be read or written |
| `RF_ERROR_CYCLE` | a node would become its own ancestor |
| `RF_ERROR_READ_ONLY` | the property is computed |
| `RF_ERROR_INTERNAL` | a bug was caught at the boundary (panics never cross it) |
| `RF_ERROR_PARSE` | markup, CSS or SVG could not be parsed. `rfGetLastError` has `line:col: message` lines |

**Values.** `RfValue` is a tagged struct, not a union: `type` says which fields count.

| `type` | fields |
|---|---|
| `RF_VALUE_TYPE_NULL` | none (reset to the default) |
| `RF_VALUE_TYPE_BOOL`, `INT`, `COLOR`, `ATOM`, `NODE` | `integer` (colors are straight alpha `0xAARRGGBB`) |
| `RF_VALUE_TYPE_FLOAT` | `number[0]` |
| `RF_VALUE_TYPE_STRING` | `string` + `stringLength` (UTF-8, not NUL-terminated) |
| `RF_VALUE_TYPE_LENGTH` | `number[0]` and `unit` (`RF_LENGTH_UNIT_PX`, `PERCENT`, `AUTO`, `CALC`: `number[0]` percent plus `number[1]` px) |
| `RF_VALUE_TYPE_EDGES` | `number[0..4]` top, right, bottom, left |

A string value is converted like CSS text. So the easy way to set any property is a string: `"12"`, `"#ffa040"`, `"column"`, `"calc(100% - 8px)"`. Typed values are for speed.

**Input and actions.** `rfInput` takes an `RfInputEvent` (`sType`, `type`, `x`, `y`, `dx`, `dy`, `button`, `key`, `character`, `modifiers`, `text`, `data`). Call `rfUpdate` first, so there is a layout to hit. The fields `pointerKind` (mouse, pen, touch), `pointerId`, `pressure`, `tiltX`, `tiltY` and `timestampNs` (nanoseconds on a monotonic clock) are there for touch, pen and latency work; fill them when you know them, the engine does not use them yet.
Drags from other apps are input too: `RF_INPUT_DROP_ENTER` (`text`: the offered MIME types, one per line), `RF_INPUT_DROP_MOVE`, `RF_INPUT_DROP_LEAVE` and `RF_INPUT_DROP` (`text`: the MIME type, `data` + `dataLength`: the bytes). After each enter and move, `rfAcceptDrop` gives the MIME type the node under the pointer takes: accept the window's drag in it, or refuse on `RF_EMPTY`. `RF_INPUT_POINTER_CANCEL` tells the UI that the system took the pointer (a drag out of the window started).
Actions come out of `rfNextAction` one by one (`RF_EMPTY` when done) as `RfAction`: `event`, `name` + `nameLength`, `node`, `target`, `x`, `y`, `dx`, `dy`, `button`, `key`, `character`, `modifiers`, `payload` (what a native widget sent, or for `RF_ACTION_DROP` the file paths, the text or a dropped image's name), `eventName` + `eventNameLength` (the event as text: it tells apart widget events that come as `RF_ACTION_EMIT`, like `preview` or `close`). See [the actions model](markup.md#events-and-actions).

**Lifetimes of returned pointers.**

| pointer | valid until |
|---|---|
| `RfAction.name`, `RfAction.eventName`, the string of `RfAction.payload` | the next `rfInput` or `rfUpdate` of the context. With a window: the next `rfPollEvents` or `rfRenderWindow`, or the return of the frame callback of `rfRun`. So you can take all actions first and read them after |
| `RfAppEvent.text` | the next `rfNextAppEvent` |
| `RfAppEvent.window` | the window is destroyed. `rfDestroyWindow` (and `rfDestroyApp`) also drops the events of that window that still wait, so `rfNextAppEvent` never gives the handle of a destroyed window |
| the `userData` and the functions of an `RfNativeWidgetInfo` | the type is registered again, or the context is destroyed. After a new registration (hot reload) every later callback, also `destroy` of instances that exist already, uses the new table: the old code can be unloaded |
| the `userData` of an undo step (`rfUndoPush`) | its `freeData` callback runs (once, when the step is dropped) |
| the MIME type from `rfAcceptDrop` | the next `rfAcceptDrop` call |
| text from `rfDumpTree`, `rfDumpAccessibility` and `rfDumpRegions` | the next dump call |
| text from `rfGetLastError` | the next failing call |
| text from `rfGetText` and `rfGetTextContent` | the next call of either |
| `rfGetComputedValue` string data | the next `rfGetComputedValue` call |
| `RfDestroyedNode` array of the destroy callback | the end of the callback |
| `rfGetAtomName`, `RfTypeInfo.doc`, `RfPropertyInfo.doc`, `RfEventInfo.doc`, `rfGetSchemaJson` | the context (or process) lifetime |
| `rfGetProperty` string data | the node changes |

**Structs that can grow** start with `sType` and `pNext` (Vulkan style). Zero a struct you give to the library and set its `sType`: the library refuses one with a wrong `sType` (`RF_ERROR_INVALID_ARGUMENT`). Structs the library fills come back with `sType` set and `pNext` NULL. In C++ `rf::init<RfInputEvent>()` makes a zeroed struct with its `sType`; in Python the constructor sets it (but the elements of a ctypes array are not constructed: set their `sType` yourself).

**Enums.** Values from `RF_EXTENSION_ENUM_BASE` (1000000000) up are kept for extensions. A newer library may return enum values (an action event, an `sType`) that your code does not know: skip them, never fail.

**Versioning** follows Vulkan: `RF_MAKE_VERSION(major, minor, patch)`; `RF_HEADER_VERSION` is the version of the header you compile against, `rfGetApiVersion()` the version of the library. A context accepts callers written for the same major version and an older or equal minor version. **Before 1.0 nothing is released and the API changes freely**: the version stays 0.1.0, so rebuild your bindings with the library. `spec/renderfi.abi` records every struct size and offset, enum value and function signature, and the C and Rust compilers are checked against it on every build. From 1.0 on, `spec/ABI-CHANGES.md` says what each version changed, and CI fails when the ABI changes without a new version and a note.

**Loaders.** `rfGetProcAddress("rfCreateContext", 15)` returns any function of the library by name (cast it to its `PFN_rfCreateContext` type), for bindings that open the library at run time. `rfEnumerateExtensions` lists the extensions (none yet).

## C

```c
// from: examples/c/guide.c#c-helpers
/* Every call returns an RfResult. Negative values are errors. */
#define CHECK(call) do { RfResult r_ = (call); if (r_ < 0) { fprintf(stderr, "%s:%d %s -> %d\n", __FILE__, __LINE__, #call, r_); return 1; } } while (0)

/* Types and properties are named by atoms (interned strings). */
static RfAtom atom(RfContext ctx, const char* s) { return rfIntern(ctx, s, strlen(s)); }

/* RfValue is a tagged struct, not a union. A string value points at your bytes: keep them alive during the call. */
static RfValue string_value(const char* s) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_STRING; v.string = s; v.stringLength = strlen(s);
    return v;
}

static int set(RfContext ctx, RfNode node, const char* prop, const char* value) {
    RfValue v = string_value(value);
    return rfSetProperty(ctx, node, atom(ctx, prop), &v);
}

/* A node with its place and looks in one call. parent 0: no parent. NULL: not set. */
static int make(RfContext ctx, RfNode parent, const char* type, const char* classes, const char* css, const char* text, RfNode* out) {
    RfNodeCreateInfo ci; memset(&ci, 0, sizeof ci);
    ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
    ci.typeName = type; ci.typeNameLength = strlen(type);
    ci.parent = parent;
    ci.classes = classes; ci.classesLength = classes ? strlen(classes) : 0;
    ci.style = css; ci.styleLength = css ? strlen(css) : 0;
    ci.text = text; ci.textLength = text ? strlen(text) : 0;
    return rfCreateNode(ctx, &ci, out);
}
```

```c
// from: examples/c/guide.c#c-setup
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>"
    "  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>"
    "  <text id='title'>{title} ({len(files)} files)</text>"
    "  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>"
    "  <canvas src='plot' style='height: 60; background-color: #111317'/>"
    "</box>";

/* Load markup, style it, fill its data, and add a button made in code. */
static int setup(RfContext ctx, RfNode* root, RfNode* button) {
    CHECK(rfLoadMarkup(ctx, MARKUP, strlen(MARKUP), root)); /* RF_ERROR_PARSE: read the text with rfGetLastError */
    CHECK(rfSetRoot(ctx, *root));

    const char* css = ".btn:hover { background-color: #454953 }";
    CHECK(rfSetStylesheet(ctx, "theme", 5, css, strlen(css))); /* same name again: replace it */

    /* the state is in signals: a value and a list, written as one step.
       The markup reads them in braces; only their readers change. */
    RfField f1[1] = { { "name", 4, string_value("main.c") } };
    RfField f2[1] = { { "name", 4, string_value("renderfi.h") } };
    RfRow rows[2] = { { "a", 1, f1, 1 }, { "b", 1, f2, 1 } };
    RfSignalWrite writes[2] = {
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET, .path = "title", .pathLength = 5, .value = string_value("Hello from C") },
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET_LIST, .path = "files", .pathLength = 5, .pRows = rows, .rowCount = 2 },
    };
    CHECK(rfWriteSignals(ctx, writes, 2));

    /* markup gives no handles to its nodes: keep the handles of nodes you make yourself */
    CHECK(make(ctx, *root, "box", "btn", NULL, NULL, button));
    CHECK(set(ctx, *button, "on-click", "go"));
    RfNode label;
    CHECK(make(ctx, *button, "text", NULL, NULL, "Go", &label));
    return 0;
}
```

```c
// from: examples/c/guide.c#c-input
/* Click a node like a user, then read the actions it caused. Returns how many were named `expect`. */
static int click(RfContext ctx, RfNode node, const char* expect, int* found) {
    RfRect r;
    CHECK(rfUpdate(ctx, 480, 300)); /* input needs a layout */
    CHECK(rfGetLayout(ctx, node, &r));

    RfInputEvent e; memset(&e, 0, sizeof e);
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT; /* every struct with an sType must have it set */
    e.x = r.x + r.width / 2; e.y = r.y + r.height / 2;
    e.type = RF_INPUT_POINTER_MOVE; CHECK(rfInput(ctx, &e));
    e.type = RF_INPUT_POINTER_DOWN; e.button = RF_POINTER_BUTTON_PRIMARY; CHECK(rfInput(ctx, &e));
    e.type = RF_INPUT_POINTER_UP; CHECK(rfInput(ctx, &e));

    /* the UI never calls your code: it queues actions, and you read them */
    RfAction a;
    while (rfNextAction(ctx, &a) == RF_SUCCESS) { /* RF_EMPTY when the queue is empty */
        printf("action %.*s (event %d)\n", (int)a.nameLength, a.name, a.event); /* name: valid until the next rfInput or rfUpdate */
        if (a.nameLength == strlen(expect) && memcmp(a.name, expect, a.nameLength) == 0) (*found)++;
    }
    return 0;
}
```

```c
// from: examples/c/guide.c#c-drop
/* A drag from another app (a file manager) onto a node with on-drop. Feed the window's drag events as
   input; after each enter and move, rfAcceptDrop says which MIME type to accept in the window (RF_EMPTY:
   refuse). The drop action's payload is the file paths (one per line), the text, or an image's name. */
static int drop_files(RfContext ctx, RfNode root, int* dropped) {
    RfNode zone;
    CHECK(make(ctx, root, "box", NULL, "height: 40", NULL, &zone));
    CHECK(set(ctx, zone, "on-drop", "open.files"));
    CHECK(set(ctx, zone, "drop-accept", "files"));
    RfRect r;
    CHECK(rfUpdate(ctx, 480, 300));
    CHECK(rfGetLayout(ctx, zone, &r));

    RfInputEvent e; memset(&e, 0, sizeof e);
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.x = r.x + r.width / 2; e.y = r.y + r.height / 2;
    const char* offered = "text/uri-list\ntext/plain"; /* the offered MIME types, one per line */
    e.type = RF_INPUT_DROP_ENTER; e.text = offered; e.textLength = strlen(offered);
    CHECK(rfInput(ctx, &e));
    const char* mime; size_t mimeLength;
    if (rfAcceptDrop(ctx, &mime, &mimeLength) != RF_SUCCESS) return 1; /* tell the window to accept this type */
    printf("accept %.*s\n", (int)mimeLength, mime);

    const char* files = "file:///home/me/notes.txt\r\n"; /* what the window delivers on drop */
    e.type = RF_INPUT_DROP; e.text = "text/uri-list"; e.textLength = 13;
    e.data = files; e.dataLength = strlen(files);
    CHECK(rfInput(ctx, &e));
    RfAction a;
    while (rfNextAction(ctx, &a) == RF_SUCCESS) {
        if (a.event == RF_ACTION_DROP && a.payload.type == RF_VALUE_TYPE_STRING) {
            printf("dropped: %.*s\n", (int)a.payload.stringLength, a.payload.string);
            (*dropped)++;
        }
    }
    return 0;
}
```

```c
// from: examples/c/guide.c#c-draw
/* A canvas takes a list of draw commands. An image takes pixels (premultiplied 0xAARRGGBB). */
static int draw(RfContext ctx) {
    RfDrawCommand cmds[3]; memset(cmds, 0, sizeof cmds);
    cmds[0].verb = RF_DRAW_VERB_MOVE_TO;  cmds[0].v[0] = 0;  cmds[0].v[1] = 50;
    cmds[1].verb = RF_DRAW_VERB_CUBIC_TO; cmds[1].v[0] = 80; cmds[1].v[1] = 50; cmds[1].v[2] = 120; cmds[1].v[3] = 5; cmds[1].v[4] = 300; cmds[1].v[5] = 10;
    cmds[2].verb = RF_DRAW_VERB_STROKE;   cmds[2].color = 0xFF4A8CFF; cmds[2].v[0] = 2;
    CHECK(rfSetDrawing(ctx, "plot", 4, cmds, 3));

    uint32_t pixels[4] = { 0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF };
    CHECK(rfSetImage(ctx, "dots", 4, 2, 2, pixels, 4));
    return 0;
}
```

```c
// from: examples/c/guide.c#c-thread
typedef struct { RfContext ctx; RfNode parent; } Job;

/* Another thread may call functions marked `any` in the spec. Its changes are queued
   and applied together at the next rfUpdate on the owner thread. */
static void* worker(void* p) {
    Job* job = (Job*)p;
    RfNode text; /* the handle is valid at once */
    RfResult r = make(job->ctx, job->parent, "text", NULL, NULL, "added from a worker thread", &text); /* RF_QUEUED: not applied yet */
    return r == RF_QUEUED ? p : NULL;
}
```

A type registered with `rfRegisterType` is known on every thread from then on: a worker can `rfCreateNode` it and read it with `rfFindType`, `rfEnumerateTypes`, `rfGetTypeInfo` and `rfGetPropertyInfo`. Registering itself is an owner-thread call (`RF_ERROR_WRONG_THREAD` elsewhere). `examples/c/hello.c` does this.

Render targets, image files and your own widget type:

```c
// from: examples/c/guide.c#c-more
/* A render target: a texture that <image src="thumb"/> shows. The node is drawn into it (UI to texture)
   before the next frame. Sizes are in device pixels. */
static int thumbnail(RfContext ctx, RfNode node) {
    CHECK(rfCreateTarget(ctx, "thumb", 5, 160, 100));
    CHECK(rfRenderNodeToTarget(ctx, "thumb", 5, node, 1.0f, 0xFF000000u));
    return 0;
}

/* Decode an image file you have in memory (PNG, JPEG, BMP, ICO, TGA, QOI, PSD, HDR, DDS) and show it in
   <image src="name"/>. RF_ERROR_PARSE on a bad file: rfGetLastError has the reason. */
static int load_image_file(RfContext ctx, const char* name, const char* path) {
    FILE* f = fopen(path, "rb");
    if (!f) return 1;
    static unsigned char buf[1 << 20];
    size_t n = fread(buf, 1, sizeof buf, f);
    fclose(f);
    CHECK(rfLoadImage(ctx, name, strlen(name), buf, n));
    return 0;
}

/* Your own widget type, usable in markup by name: a "knob" with a value property, defaults for the
   base type (size, look, a drag handler) and a role. Its events come back as actions. */
static int register_knob(RfContext ctx) {
    RfPropertyDesc props[1]; memset(props, 0, sizeof props);
    props[0].sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
    props[0].name = "value"; props[0].nameLength = 5;
    props[0].valueType = RF_VALUE_TYPE_FLOAT;
    props[0].flags = RF_PROPERTY_PAINT_BIT;
    props[0].defaultValue.type = RF_VALUE_TYPE_FLOAT; props[0].defaultValue.number[0] = 0.5;
    props[0].doc = "0 to 1"; props[0].docLength = 6;

    const char* defaults[][2] = { { "width", "24px" }, { "height", "24px" }, { "border-radius", "12" },
                                  { "background-color", "#4a8cff" }, { "on-drag", "knob.turn" }, { "role", "slider" } };
    RfField fields[6];
    for (int i = 0; i < 6; i++) { /* a string default is parsed like CSS text */
        memset(&fields[i], 0, sizeof fields[i]);
        fields[i].name = defaults[i][0]; fields[i].nameLength = strlen(defaults[i][0]);
        fields[i].value = string_value(defaults[i][1]);
    }
    RfTypeCreateInfo info; memset(&info, 0, sizeof info);
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    info.name = "knob"; info.nameLength = 4;
    info.base = "box"; info.baseLength = 3;
    info.doc = "A round knob."; info.docLength = 13;
    info.pProperties = props; info.propertyCount = 1;
    info.pDefaults = fields; info.defaultCount = 6;
    RfTypeId type;
    CHECK(rfRegisterType(ctx, &info, &type));
    return 0;
}
```

The keys are `RfKey` values; `RF_KEY_FUNCTION` is a function key (F1 to F24), with its number in `character`.

Build and run: `scripts/check_guide.sh`, or by hand:

```sh
cargo build --release -p rf-capi
cc -std=c11 -Iinclude my_app.c target/release/librenderfi_c.a -lpthread -ldl -lm -o my_app
```

On Windows: `scripts\check_guide.cmd` (or `scripts\check_guide.ps1`), or by hand from a Visual Studio developer prompt:

```bat
cargo build --release -p rf-capi
cl /std:c11 /MD /utf-8 /Iinclude my_app.c /link target\release\renderfi_c.lib kernel32.lib ws2_32.lib userenv.lib ntdll.lib ...
```

The list of system libraries is long. rustc prints it (`cargo rustc --release -p rf-capi --lib --crate-type staticlib -- --print native-static-libs`), and the scripts keep it in `target\release\renderfi_c.lib.native-libs.txt`. `clang-cl` takes the same options as `cl`.

A larger example, with reflection (listing every type and property) and error handling, is `examples/c/hello.c`.

### Profiling from C

The profiler measures C code too. `rfTraceName` gives the id of a zone or counter name: call it once per name and keep the id. `rfTraceBegin` and `rfTraceEnd` time what is between them on the calling thread (they nest, and every begin needs its end on the same thread). `rfTraceCounter` records a number over time, and `rfTraceFrameMark` ends a frame. The engine's own zones (`ui.update`, `ui.layout`, ...) nest inside yours.

```c
// from: examples/c/guide.c#c-trace
/* Profiling: zones time your code, counters record numbers, a frame mark
   ends each frame. Get a name's id once and keep it. While tracing is off
   each call costs one branch. rfTraceSave writes Chrome trace JSON for
   ui.perfetto.dev, or (another file name) a capture the profiler loads. */
static int traced_frames(RfContext ctx, const char* path) {
    static uint32_t frame_work, items;
    if (!frame_work) {
        frame_work = rfTraceName("app.frame", 9);
        items = rfTraceName("app.items", 9);
    }
    rfTraceSetEnabled(1);
    for (int i = 0; i < 3; i++) {
        rfTraceBegin(frame_work);
        rfTraceCounter(items, 10.0 * i);
        CHECK(rfUpdate(ctx, 480, 300)); /* the engine's own zones nest inside */
        rfTraceEnd();
        rfTraceFrameMark();
    }
    CHECK(rfTraceSave(path, strlen(path)));
    rfTraceSetEnabled(0);
    return 0;
}
```

- While tracing is off (the default), each call is one branch: leave the calls in your code.
- `rfTraceSave` writes what was recorded in the last 30 seconds. A name ending in `.json` gives Chrome trace events: open the file in [ui.perfetto.dev](https://ui.perfetto.dev). Any other name gives a capture that the renderfi profiler viewer loads (Load in its toolbar).
- In an app built on the Rust crates, the viewer (Ctrl+Shift+P) shows the zones of C code live, on the lane of the thread that made them.

### Reading the tree

Markup gives you only the root, but the whole tree can be read back: walk it (`rfGetParent`, `rfGetFirstChild`, `rfGetNextSibling`, `rfGetChildren`...), find nodes (`rfGetNodeById`, `rfQuerySelector`, `rfQuerySelectorAll` with CSS selectors, `rfHitTest` at a point), and ask about them (`rfGetNodeType`, `rfGetNodeBox`, `rfGetComputedValue`, `rfGetText`, `rfGetTextContent`). These are owner-thread reads. A node that is not there (no parent, no next sibling, no match) comes back as node 0 with `RF_EMPTY`.

```c
// from: examples/c/guide.c#c-tree
/* Read the tree back: walk it, find nodes by id or CSS selector, hit test, and read boxes,
   computed values and text. A node that is not there is node 0 with RF_EMPTY. */
static int print_tree(RfContext ctx, RfNode node, int depth) {
    RfTypeId type;
    RfTypeInfo info;
    const char* name; size_t nameLength;
    CHECK(rfGetNodeType(ctx, node, &type));
    CHECK(rfGetTypeInfo(ctx, type, &info));
    CHECK(rfGetAtomName(ctx, info.name, &name, &nameLength));
    printf("%*s%.*s\n", depth * 2, "", (int)nameLength, name);
    RfNode child;
    for (RfResult r = rfGetFirstChild(ctx, node, &child); r == RF_SUCCESS; r = rfGetNextSibling(ctx, child, &child))
        if (print_tree(ctx, child, depth + 1)) return 1;
    return 0;
}

static int read_tree(RfContext ctx, RfNode root, uint32_t* rowCount) {
    CHECK(rfUpdate(ctx, 480, 300)); /* boxes, hits and computed values come from the last update */
    if (print_tree(ctx, root, 0)) return 1;

    RfNode rows[8]; uint32_t count = 8;
    const char* selector = "repeat > text";
    CHECK(rfQuerySelectorAll(ctx, 0, selector, strlen(selector), &count, rows)); /* RF_INCOMPLETE: the array was too small */
    for (uint32_t i = 0; i < count; i++) {
        const char* text; size_t length;
        CHECK(rfGetText(ctx, rows[i], &text, &length)); /* valid until the next rfGetText */
        printf("row %u: %.*s\n", (unsigned)i, (int)length, text);
    }
    *rowCount = count;
    if (count == 0) return 1;

    RfNodeBox box; /* output structs come back with sType set */
    CHECK(rfGetNodeBox(ctx, rows[0], &box));
    RfNode hit;
    CHECK(rfHitTest(ctx, box.borderBox.x + 1, box.borderBox.y + 1, &hit));
    RfValue color;
    CHECK(rfGetComputedValue(ctx, rows[0], atom(ctx, "color"), &color)); /* inherited from the root's style */
    printf("row 0 at %.0f,%.0f: hit %s, color %08x\n", box.borderBox.x, box.borderBox.y, hit == rows[0] ? "the row" : "another node", (unsigned)color.integer);
    return 0;
}
```

`RfNodeBox` has the border box and the content box in layout coordinates, and `screenBox` and `toScreen`: where the node is drawn after scrolling and CSS transforms. `rfGetComputedValue` gives the value after the stylesheets, inheritance and running transitions.

### Script hosts: user data and the destroy callback

A host for a scripting language keeps one object per node. `rfSetNodeUserData` stores a pointer-sized value with a node; `rfSetNodesDestroyedCallback` sets the one callback of the context that gets every destroyed node with its user data, in a batch at the end of `rfUpdate` (and in `rfDestroyContext` for the nodes that still have user data). A garbage-collected host drops its wrapper there. The user data is cleared when the node goes, and the handle stays invalid forever.

```c
// from: examples/c/guide.c#c-life
/* A script host keeps one object per node: it stores a pointer as the node's user data and frees it in
   the destroy callback, which gets the destroyed nodes in a batch at the end of rfUpdate. */
static void RF_CALL nodes_destroyed(void* userData, const RfDestroyedNode* nodes, uint32_t count) {
    int* freed = (int*)userData;
    for (uint32_t i = 0; i < count; i++) {
        if (nodes[i].userData) { free(nodes[i].userData); (*freed)++; }
    }
    /* here thread=free functions and the user data functions work; owner calls return RF_ERROR_BUSY */
}

static int life_cycle(RfContext ctx, RfNode parent, int* freed) {
    CHECK(rfSetNodesDestroyedCallback(ctx, nodes_destroyed, freed)); /* one per context */
    RfNode node;
    CHECK(make(ctx, parent, "box", NULL, NULL, NULL, &node));
    CHECK(rfSetNodeUserData(ctx, node, malloc(64))); /* your wrapper object */
    void* wrapper;
    CHECK(rfGetNodeUserData(ctx, node, &wrapper));
    CHECK(rfDestroyNode(ctx, parent)); /* the subtree goes, our node with it */
    CHECK(rfUpdate(ctx, 480, 300)); /* the callback runs here */
    return wrapper ? 0 : 1;
}
```

### Batches

Every call across the boundary costs: a few nanoseconds from C, about a microsecond from Python's ctypes. `rfApplyCommands` takes an array of `RfCommand` (create, destroy, append, insert, detach, set root, set property, set style) and applies it as one transaction. A command names a node made earlier in the same batch with `nodeRef` or `otherRef` (its index + 1), so a whole subtree is one call. Bad commands are refused before anything changes; on the owner thread, a command that fails stops the batch and `rfGetLastError` names it.

```c
// from: examples/c/guide.c#c-batch
/* Many changes in one call: an array of commands, applied as one transaction. A command can name a
   node made by an earlier CREATE_NODE command of the batch: nodeRef or otherRef = its index + 1. */
static int add_label(RfContext ctx, RfNode parent, RfNode* label) {
    RfCommand cmds[4]; memset(cmds, 0, sizeof cmds);
    for (int i = 0; i < 4; i++) cmds[i].sType = RF_STRUCTURE_TYPE_COMMAND;
    cmds[0].type = RF_COMMAND_CREATE_NODE; cmds[0].name = atom(ctx, "text");
    cmds[1].type = RF_COMMAND_SET_PROPERTY; cmds[1].nodeRef = 1; cmds[1].name = atom(ctx, "text");
    cmds[1].value = string_value("added in a batch");
    cmds[2].type = RF_COMMAND_SET_STYLE; cmds[2].nodeRef = 1; /* CSS text, like rfSetStyle */
    cmds[2].value = string_value("color: #8ec5ff; font-size: 14");
    cmds[3].type = RF_COMMAND_APPEND_CHILD; cmds[3].node = parent; cmds[3].otherRef = 1;
    RfNode made[4];
    CHECK(rfApplyCommands(ctx, cmds, 4, made)); /* made[0] is the new text node */
    *label = made[0];
    return 0;
}
```

### Bulk set

A node with twenty settings needs one call, not twenty. `RfNodeCreateInfo` holds everything a new node needs: its type, its place in the tree (`parent`, and `hasInsertIndex` with `insertIndex` for a position other than the end), `id`, `classes` (separated by spaces), `style` (CSS declarations), `text`, an array of `RfPropertyValue` (a property by atom or by name, with an `RfValue`) and `userData`. `rfCreateNode` checks all of it first, so a bad type, parent, declaration or property makes no node at all, and `rfGetLastError` names the bad part. The order of the settings is: classes, id, CSS, text, then the properties, so a later one wins.

`rfSetStyle` takes CSS declarations for a node that exists, like the `style` attribute of HTML: `"color: red; padding: 8px 16px"`. The text is read once. Shorthands (`padding`, `margin`, `flex`, `border`, `inset`) set their longhands, and the last declaration wins. The declarations beat stylesheet rules. It is all or nothing: a bad declaration gives `RF_ERROR_INVALID_ARGUMENT`, `rfGetLastError` names it, and the node does not change. `var()` is for stylesheets and is not read here. `rfSetStyle` is an owner-thread call; `RF_COMMAND_SET_STYLE` does the same inside `rfApplyCommands`, and works on any thread for a node the batch makes itself.

`rfSetProperties` sets many typed properties of a node as one transaction. On the owner thread every value is checked first, so a bad one changes nothing.

```c
// from: examples/c/guide.c#c-bulk
/* Bulk set: a node with everything it needs in one call, and many changes of a node in one call.
   Each call is checked first, so a bad part changes nothing. */
static int bulk(RfContext ctx, RfNode parent, RfNode* card) {
    /* properties by atom or by name (when `property` is 0); the value is an RfValue */
    RfPropertyValue props[2]; memset(props, 0, sizeof props);
    for (int i = 0; i < 2; i++) props[i].sType = RF_STRUCTURE_TYPE_PROPERTY_VALUE;
    props[0].name = "on-click"; props[0].nameLength = 8; props[0].value = string_value("open.card");
    props[1].property = atom(ctx, "opacity"); props[1].value = string_value("0.9");

    RfNodeCreateInfo ci; memset(&ci, 0, sizeof ci);
    ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
    ci.typeName = "box"; ci.typeNameLength = 3;
    ci.parent = parent; /* hasInsertIndex = 1 and insertIndex = n: position n instead of the end */
    ci.id = "card"; ci.idLength = 4;
    ci.classes = "panel wide"; ci.classesLength = 10; /* separated by spaces */
    ci.style = "padding: 8px 16px; margin: 0 auto; border-radius: 6px"; ci.styleLength = strlen(ci.style);
    ci.pProperties = props; ci.propertyCount = 2; /* set after the CSS, in order */
    CHECK(rfCreateNode(ctx, &ci, card)); /* on a bad part, no node is made and rfGetLastError names it */

    /* CSS text for a node that exists, like the style attribute of HTML: one parse, shorthands work */
    const char* css = "color: #ffa040; flex: 1";
    CHECK(rfSetStyle(ctx, *card, css, strlen(css)));
    const char* bad = "color: #ff0000; width: wide";
    if (rfSetStyle(ctx, *card, bad, strlen(bad)) != RF_ERROR_INVALID_ARGUMENT) return 1; /* all or nothing: the color stays */

    /* typed values of one node in one call: one transaction */
    props[1].value = string_value("1");
    CHECK(rfSetProperties(ctx, *card, props, 2));
    return 0;
}
```

The same from Python:

```python
# from: examples/python/guide.py#py-bulk
def bulk(ctx, parent):
    """Bulk set: CSS text for a node, and many typed properties of a node in one call.
    Each call is checked first, so a bad part changes nothing."""
    card = make(ctx, parent, "box", classes="panel wide", css="padding: 8px 16px; margin: 0 auto")
    css, n = rf.utf8("color: #ffa040; flex: 1")  # like the style attribute of HTML
    check(lib.rfSetStyle(ctx, card, css, n))
    bad, n = rf.utf8("color: #ff0000; width: wide")
    assert lib.rfSetStyle(ctx, card, bad, n) == rf.RF_ERROR_INVALID_ARGUMENT  # the color stays
    props = (rf.RfPropertyValue * 2)()  # a property by name, or by atom when `property` is not 0
    for p in props:
        p.sType = rf.RF_STRUCTURE_TYPE_PROPERTY_VALUE
    props[0].name, props[0].nameLength = rf.chars("opacity")
    props[0].value = value("0.9")
    props[1].property = rf.atom(lib, ctx, "on-click")
    props[1].value = value("open.card")
    check(lib.rfSetProperties(ctx, card, props, 2))
    return card
```

What it saves (`cargo run --release -p rf-capi --example call_overhead`, 20000 changes, nanoseconds per change on one desktop machine):

| | one call each | one `rfApplyCommands` |
|---|---|---|
| set a property, from Rust through `rfGetProcAddress` pointers | 53 | 35 |
| create a node and append it, same | 115 | 62 |
| set a property, from Python ctypes | 820 | 45 for the call (plus the time Python takes to fill the array) |

## Signals

The state of a UI is in signals: values with a name that markup reads in braces. [state.md](state.md) is the model; this is how each language writes them. Every binding uses the same few C functions.

| function | what it does |
|---|---|
| `rfWriteSignals(ctx, writes, count)` | apply writes as one step. An `RfSignalWrite` has an `op`: set a value, the fields of a record, a list, a splice, a moved row, fields of one row, or a computed signal. From another thread the writes are queued (`RF_QUEUED`) |
| `rfGetSignal(ctx, path, len, &value)` | read a signal, also a computed one. `RF_EMPTY`: no value |
| `rfBindProperty(ctx, node, property, binding, len)` | what `attr={...}` does in markup: a path, an expression, or `bind path` |
| `rfCreateWatch(ctx, &info, callback, userData, &watch)` | run code when a signal, a prefix or the value of an expression changed. With no callback, the changes wait for `rfNextSignalChange` |
| `rfDestroyWatch`, `rfNextSignalChange` | end a watch; take a queued change |
| `rfDumpSignals(ctx, &text, &len)` | every signal with its value and who reads it |

In C:

```c
// from: examples/c/guide.c#c-signals
/* Signals are the state by name. A value that follows from other values is a
   computed signal: an expression, with no code and no list of dependencies.
   A watch runs code when a signal changed: for work outside the UI. */
static int saves = 0;
static void on_total(void* user, const RfSignalChange* change) {
    (void)user;
    if (change->value.type != RF_VALUE_TYPE_NULL) saves++; /* here an app saves, or sends a request */
}

static int signals(RfContext ctx) {
    const char* expr = "cart.price * cart.qty";
    RfSignalWrite writes[3] = {
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET, .path = "cart.price", .pathLength = 10, .value = { .type = RF_VALUE_TYPE_FLOAT, .number = { 2.5 } } },
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET, .path = "cart.qty", .pathLength = 8, .value = { .type = RF_VALUE_TYPE_INT, .integer = 2 } },
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_DEFINE_COMPUTED, .path = "cart.total", .pathLength = 10, .value = string_value(expr) },
    };
    CHECK(rfWriteSignals(ctx, writes, 3)); /* one step: a frame never shows half of it */

    RfWatchInfo info = { .sType = RF_STRUCTURE_TYPE_WATCH_INFO, .kind = RF_WATCH_KIND_PATH, .text = "cart.total", .textLength = 10 };
    RfWatch watch;
    CHECK(rfCreateWatch(ctx, &info, on_total, NULL, &watch));

    RfValue total; memset(&total, 0, sizeof total);
    CHECK(rfGetSignal(ctx, "cart.total", 10, &total)); /* computed now: 5 */
    if (total.integer != 5) { fprintf(stderr, "cart.total is %lld\n", (long long)total.integer); return 1; }

    RfSignalWrite more = { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET, .path = "cart.qty", .pathLength = 8, .value = { .type = RF_VALUE_TYPE_INT, .integer = 4 } };
    CHECK(rfWriteSignals(ctx, &more, 1));
    CHECK(rfUpdate(ctx, 480.0f, 300.0f)); /* the readers follow here, and the watch is called once */
    if (saves != 1) { fprintf(stderr, "the watch ran %d times\n", saves); return 1; }
    CHECK(rfDestroyWatch(ctx, watch));
    return 0;
}
```

In C++, `rf::Signal<T>` is a typed handle, `rf::setComputed` names a derived value and `rf::watch` takes a callable:

```cpp
// from: examples/cpp/guide.cpp#cpp-signals
// rf::Signal<T> is a typed handle of a signal. A value that follows from other
// values is a computed signal: an expression, with no list of dependencies.
// rf::watch runs a callable when a signal changed: for work outside the UI.
static void signals(rf::Context& ui) {
    rf::Signal<double> price{ui, "cart.price", 2.5};
    rf::Signal<int64_t> qty{ui, "cart.qty", 2};
    rf::setComputed(ui, "cart.total", "cart.price * cart.qty");

    int saves = 0;
    rf::SignalWatch watch = rf::watch(ui, "cart.total", [&](const RfSignalChange&) { saves++; });  // it ends with the object

    qty = 3;   // a write
    qty += 1;  // read, then write
    int64_t n = qty;
    rf::Signal<double> total{ui, "cart.total"};  // a computed signal reads like any other
    if (n != 4 || total.get() != 10.0) throw rf::Error(RF_ERROR_INVALID_ARGUMENT, "cart.total is not 10");
    ui.update(480, 300);  // the readers follow here, and the watch is called once
    if (saves != 1) throw rf::Error(RF_ERROR_INVALID_ARGUMENT, "the watch did not run once");
}
```

In Python, `rf.Model` makes signals attributes of an object, and `@model.watch` is the watch:

```python
# from: examples/python/guide.py#py-signals
class Cart(rf.Model):
    """Signals as attributes: reading reads the signal, setting writes it."""
    price = rf.signal("cart.price", 2.5)
    qty = rf.signal("cart.qty", 2)
    total = rf.signal("cart.total")  # a computed signal: see below

def signals(ctx):
    cart = Cart(lib, ctx)
    # a value that follows from other values is a computed signal: an expression,
    # with no code and no list of dependencies
    rf.set_computed(lib, ctx, "cart.total", "cart.price * cart.qty")
    saves = []

    @cart.watch("cart.total")  # a watch: for work outside the UI (save, send)
    def save(change):
        saves.append(change.value)

    cart.qty = 4
    assert cart.total == 10, cart.total  # true at once: computed when it is read
    check(lib.rfUpdate(ctx, 480.0, 300.0))  # the readers follow here, and the watch runs once
    assert saves == [10], saves
    cart.close()
```

In Swift, `@Signal` is a property wrapper for the properties of a `SignalModel` class (this part of the wrapper is written by hand in `crates/rf-gen/src/signals.swift`):

```swift
final class SignUp: SignalModel {
    @Signal("form.name") var name = ""
    @Signal("form.agree") var agree = false
}

let model = SignUp(ui)
model.name = "Ada"                                              // one write
model.onChange("form.name") { (name: String) in draft.save(name) }  // a watch
try ui.setComputed("form.valid", "len(trim(form.name)) > 0 && form.agree")
let valid: Bool = ui.signal("form.valid") ?? false
```

In AngelScript, `IntSignal`, `FloatSignal`, `BoolSignal` and `StringSignal` are typed handles, with `ui.data.set`, `ui.data.signal` and `ui.data.setComputed` (`examples/angelscript/scripts/signals.as`):

```text
IntSignal count(ui, "cart.count", 0);   // a signal that has a value keeps it
count = count.get() + 1;
ui.data.setComputed("cart.total", "cart.count * cart.price");
ui.data.set("cart.note", Value("full"));
```

The rules are the same in every language: a value that follows from other values is a computed signal or an expression in markup, with no list of dependencies; a watch is for work outside the UI.

## C++

`renderfi.hpp` is generated by rules, so it is always complete:

- `rf::Context` owns the `RfContext` (made in the constructor, destroyed in the destructor, movable, not copyable). It has the methods of the group `ui`, and its parts are members: `rfSetStylesheet(ctx, ...)` is `ui.styles.set(...)`, `rfLoadPlugins` is `ui.engine.plugins.load(...)` (see [Objects](#objects)).
- `rf::Node` is a node and its context, with the methods of the group `node`: `rfSetProperty(ctx, node, ...)` is `node.set("text", rf::value("Hi"))`, `rfGetLayout` is `node.layout()`. A part of a node is a function: `node.tree().addItem(...)`. A method that gives back a node gives an `rf::Node`; `ui.node(handle)` makes one from a handle. An `rf::Node` converts to `RfNode`.
- An `RfAtom` parameter of a method of the context, a part or a node also takes the name: `node.get("value")`.
- The groups without a handle are namespaces: `rf::trace::begin(id)`, `rf::library::getFeatures()`.
- `const char* x` + `size_t xLength` become one `std::string_view`.
- A pointer + length pair that is returned becomes a returned `std::string_view`.
- The two-call array idiom becomes a returned `std::vector`.
- A single out pointer becomes the return value.
- A negative `RfResult` throws `rf::Error` (with `code` and the message of `rfGetLastError`).
- `rf::value(...)` makes a value (an `rf::Value`, which converts to `RfValue`) from a string, a number or a `bool`. `ui.atom("name")` interns a name.
- A function marked `empty` in the spec (it may return `RF_EMPTY`) returns a `std::optional` when it gives back a struct: `ui.nextAction()` has no value when there are no more actions. `RF_EMPTY` is not an error, so it does not throw. The tree reads give back a node: "no such node" is node 0.
- A handle the caller owns (`destroy=` in the spec) comes back in a class that frees it: `ui.engine.owners.create("tools")` is an `rf::Owner` (move only; `release()` keeps the handle).
- A function whose answer comes later (`async=` in the spec) is a method of `rf::Pending` that returns a `std::future`: `std::future<rf::ActionAnswer> due = pending.setTimer(ui.handle(), "tick", 100, 0);`. Give the `Pending` every action and app event you take (`pending.feed(*action)`); the answer completes the future, and a failure event sets `rf::Error`.
- A method's doc says how long what it gives back is valid (`life=` in the spec): a `std::string_view` result points into library memory.
- `rf::init<T>()` makes a zeroed extensible struct with its `sType` set.
- A struct with an `sType` or a string has a C++ form without the `Rf` prefix (`rf::RenderToImageInfo`): `sType` is set, every other field starts at zero (`pNext` is `nullptr`), and a string is one `std::string_view`. A method that takes the C struct also takes the C++ one, so C++20 designated initializers work: `ui.renderToImage({.path = "out.png", .width = 560, .height = 180})`. In C++17, set the fields one by one. `x.c()` gives the C struct; the C ABI is the same.
- Optional pointers at the end of a function default to `nullptr`. An optional byte array out becomes a returned `rf::Bytes` (`data`, `size`): `rf::Bytes jpeg = ui.renderToImage({.format = RF_IMAGE_FORMAT_JPEG, .width = 560, .height = 180});`.

```cpp
// from: examples/cpp/guide.cpp#cpp-setup
// rf::Context owns the RfContext. Methods are the C functions without the "rf"
// prefix and the context argument. A negative RfResult throws rf::Error.
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>"
    "  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>"
    "  <text id='title'>{title} ({len(files)} files)</text>"
    "  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>"
    "  <canvas src='plot' style='height: 60; background-color: #111317'/>"
    "</box>";

// rf::value makes an RfValue. A string value points at your bytes: keep them alive during the call.
static void setup(rf::Context& ui, RfNode& root, RfNode& button) {
    root = ui.loadMarkup(MARKUP);  // throws rf::Error with the parse problems
    ui.setRoot(root);
    ui.setStylesheet("theme", ".btn:hover { background-color: #454953 }");

    // the state is in signals: the markup reads them in braces
    rf::setSignal(ui, "title", "Hello from C++");
    RfField f1[1] = {{"name", 4, rf::value(std::string_view("main.cpp"))}};
    RfField f2[1] = {{"name", 4, rf::value(std::string_view("renderfi.hpp"))}};
    RfRow rows[2] = {{"a", 1, f1, 1}, {"b", 1, f2, 1}};
    RfSignalWrite list = rf::init<RfSignalWrite>();  // sType is set
    list.op = RF_SIGNAL_OP_SET_LIST;
    list.path = "files";
    list.pathLength = 5;
    list.pRows = rows;
    list.rowCount = 2;
    ui.writeSignals(&list, 1);

    // markup gives no handles to its nodes: keep the handles of nodes you make yourself
    auto set = [&](RfNode node, const char* prop, std::string_view text) {
        RfValue v = rf::value(text);
        ui.setProperty(node, ui.atom(prop), &v);
    };
    // one call makes a node with its parent, classes and text (RfNodeCreateInfo has more: id, CSS, properties)
    // (rf::NodeCreateInfo: sType is set, the strings are std::string_view, an empty one is none)
    auto make = [&](RfNode parent, std::string_view type, std::string_view classes, std::string_view text) {
        return ui.createNode({.typeName = type, .parent = parent, .classes = classes, .text = text});
    };
    button = make(root, "box", "btn", {});
    set(button, "on-click", "go");
    make(button, "text", {}, "Go");
}
```

```cpp
// from: examples/cpp/guide.cpp#cpp-input
// Click a node like a user, then read the actions it caused.
static int click(rf::Context& ui, RfNode node, std::string_view expect) {
    ui.update(480, 300);  // input needs a layout
    RfRect r = ui.getLayout(node);  // out parameters became return values
    float x = r.x + r.width / 2, y = r.y + r.height / 2;
    ui.input({.type = RF_INPUT_POINTER_MOVE, .x = x, .y = y});
    ui.input({.type = RF_INPUT_POINTER_DOWN, .x = x, .y = y, .button = RF_POINTER_BUTTON_PRIMARY});
    ui.input({.type = RF_INPUT_POINTER_UP, .x = x, .y = y});

    int found = 0;
    for (;;) {
        std::optional<RfAction> a = ui.nextAction();
        if (!a) break;  // the queue is empty (RF_EMPTY: nothing to give back)
        std::string_view name(a->name, a->nameLength);  // valid until the next input or update
        std::printf("action %.*s\n", (int)name.size(), name.data());
        if (name == expect) found++;
    }
    return found;
}
```

```cpp
// from: examples/cpp/guide.cpp#cpp-draw
// A canvas takes draw commands, an image takes premultiplied 0xAARRGGBB pixels.
static void draw(rf::Context& ui) {
    RfDrawCommand cmds[3]{};
    cmds[0].verb = RF_DRAW_VERB_MOVE_TO;  cmds[0].v[1] = 50;
    cmds[1].verb = RF_DRAW_VERB_CUBIC_TO; cmds[1].v[0] = 80; cmds[1].v[1] = 50; cmds[1].v[2] = 120; cmds[1].v[3] = 5; cmds[1].v[4] = 300; cmds[1].v[5] = 10;
    cmds[2].verb = RF_DRAW_VERB_STROKE;   cmds[2].color = 0xFF4A8CFF; cmds[2].v[0] = 2;
    ui.setDrawing("plot", cmds, 3);
    uint32_t pixels[4] = {0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF};
    ui.setImage("dots", 2, 2, pixels, 4);
}
```

```cpp
// from: examples/cpp/guide.cpp#cpp-tree
// Read the tree back. Lists come back as std::vector, text as std::string_view
// (valid until the next text call), and "not there" as node 0.
static size_t read_tree(rf::Context& ui) {
    ui.update(480, 300);  // boxes and computed values come from the last update
    std::vector<RfNode> rows = ui.querySelectorAll(0, "repeat > text");  // 0: the whole tree
    for (RfNode row : rows) {
        std::string_view text = ui.getText(row);
        RfNodeBox box = ui.getNodeBox(row).value();  // no value (RF_EMPTY) for a node that is not laid out
        std::printf("%.*s at %.0f,%.0f\n", (int)text.size(), text.data(), box.borderBox.x, box.borderBox.y);
    }
    RfNode list = ui.getParent(rows.at(0));
    std::printf("the list has %u children\n", ui.getChildCount(list));
    return rows.size();
}
```

```cpp
// from: examples/cpp/guide.cpp#cpp-thread
// Another thread may call the functions marked `any` in the spec. Its changes are
// queued, and applied together at the next update() on the owner thread.
static void add_from_thread(rf::Context& ui, RfNode parent) {
    std::thread([&ui, parent] {
        // the handle is valid at once; the node is queued (RF_QUEUED)
        ui.createNode({.typeName = "text", .parent = parent, .text = "added from a worker thread"});
    }).join();
}
```

### Profiling from C++

The same functions, in the namespace `rf::trace` (made by rf-gen from the spec, like the rest of the header): `rf::trace::name`, `begin`, `end`, `counter`, `frameMark`, `setEnabled` and `save`. `rf::trace::Zone` times the rest of a scope, so an early `return` or an exception still ends the zone.

```cpp
// from: examples/cpp/guide.cpp#cpp-trace
// Profiling: rf::trace::Zone times the rest of a scope, counter() records a
// number, frameMark() ends a frame. Keep the name ids (static). While tracing
// is off each call costs one branch.
static void traced_frames(rf::Context& ui, std::string_view path) {
    static const uint32_t frame_work = rf::trace::name("app.frame");
    static const uint32_t items = rf::trace::name("app.items");
    rf::trace::setEnabled(1);
    for (int i = 0; i < 3; i++) {
        {
            rf::trace::Zone zone(frame_work);
            rf::trace::counter(items, 10.0 * i);
            ui.update(480, 300);  // the engine's own zones nest inside
        }
        rf::trace::frameMark();
    }
    rf::trace::save(path);  // .json: Chrome trace events for ui.perfetto.dev
    rf::trace::setEnabled(0);
}
```

Build and run: `scripts/build_cpp_example.sh` for `examples/cpp/hello.cpp`, or `scripts/check_guide.sh` for the code above (Windows: `scripts\build_cpp_example.cmd`, `scripts\check_guide.cmd`).

## Python

`bindings/python/renderfi.py` is a `ctypes` module in two layers. `rf.load(path)` loads `librenderfi_c.so` and gives every function its argument and result types.

- **The objects.** `rf.Context(lib)` makes a context and frees it with `close()` or at the end of a `with` block. It has the methods of the group `ui` in snake_case, and its parts are attributes: `ui.load_markup(text)`, `ui.styles.set("app", css)`, `ui.engine.plugins.load(info)`, `ui.data.set_list(...)`, `ui.locale.format_number(...)` (see [Objects](#objects)). A node is an `rf.Node` with the methods of the group `node`: `node.set("text", "Hi")`, `node.layout()`, `node.parent()`, and its parts are properties (`node.tree.add_item(...)`). A string is a `str`; a value is a `str`, a number, a `bool` or an `RfValue`; an atom is the atom or its name. A string, bytes, a list (the two-call idiom) or one value given back is the return value, a node given back is an `rf.Node`, and `None` stands for `RF_EMPTY`. A negative result raises `rf.RenderFiError` with the text of `rfGetLastError`. `App`, `Window` and `Store` are classes too (`rf.App.create(lib, info)`, `app.create_window(info)`).
- **The raw layer.** Every function keeps its C name and signature: `lib.rfSetProperty(ctx, node, atom, ctypes.byref(value))`. A function that takes a callback, or gives back more than one value, is only there (`lib.rfRun`, `lib.rfSetNodesDestroyedCallback`). `ui.lib` and `ui.handle` are the library and the context handle; `node.handle` is the node handle. Helpers: `rf.utf8(text) -> (pointer, length)`, `rf.atom(lib, ctx, name)`, `rf.string_value(text)`, `rf.last_error(lib, ctx)`.
- Structs take keyword arguments; fields left out are zero, and an extensible struct gets its `sType` by itself. A `str` for a string field sets the pointer and the length, and the struct keeps the bytes: `rf.RfRenderToImageInfo(path="out.png", width=640, height=200)`. Setting the field later works the same way (`info.path = "b.png"`). Keep the struct alive while C reads it.
- The spec's marks give a few helpers on top of the raw layer. A function marked `empty` with one result has a snake-case helper that returns `None` for `RF_EMPTY`: `rf.next_action(lib, ctx)`. A function that makes a handle the caller owns (`destroy=`) has one that returns an `rf.Owned` for a `with` block. A function whose answer comes later (`async=`) is a method of `rf.Pending` that returns a future: an asyncio future inside a running loop (await it), else a `concurrent.futures.Future`. Give the `Pending` every action and app event you take (`pending.feed(e)`). One whose answer comes to its own callback is a method of its part with `_async`: `ui.net.fetch_async(info)`.

```python
# from: examples/python/guide.py#py-marks
def marks():
    """The helpers made from the spec's marks: a context freed by `with`, None
    for RF_EMPTY, and a future for an answer that comes later."""
    info = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, loadDefaultFonts=0)
    with rf.create_context(lib, info) as ctx:  # rfDestroyContext at the end of the block
        assert rf.get_root(lib, ctx) is None  # no root yet: RF_EMPTY
        pending = rf.Pending()
        due = pending.set_timer(lib, ctx, "tick", 1, 0)  # no asyncio loop runs: a concurrent future
        while not due.done():
            time.sleep(0.005)
            check(lib.rfUpdate(ctx, 100.0, 100.0))  # rfUpdate queues the timer's action
            while (action := rf.next_action(lib, ctx)) is not None:
                pending.feed(action)  # the answer completes the future
        return due.result().texts["name"]
```
- A widget drawn and driven by Python: `rf.NativeWidget` and `rf.register_native_widget`, see [native-widgets.md](native-widgets.md#python).

```python
# from: examples/python/guide.py#py-helpers
import renderfi as rf

lib_name = {"darwin": "librenderfi_c.dylib", "win32": "renderfi_c.dll"}.get(sys.platform, "librenderfi_c.so")
lib = rf.load(os.path.join(root_dir, "target", "release", lib_name))  # every function has its types

def check(result):
    """Negative results are errors. rfGetLastError has the details of a parse error."""
    if result < 0:
        raise RuntimeError(f"renderfi call failed: {result}")
    return result

keep = []  # ctypes does not keep the bytes of a string value alive: hold them here

def value(text):
    v = rf.string_value(text)
    keep.append(v)
    return v

def field(name, text):
    f = rf.RfField(name=name, value=value(text))  # a str sets the pointer and the length
    keep.append(f)  # it holds the bytes of name
    return f

def set_property(ctx, node, prop, text):
    check(lib.rfSetProperty(ctx, node, rf.atom(lib, ctx, prop), ctypes.byref(value(text))))

def make(ctx, parent, type_name, classes=None, css=None, text=None):
    """A node with its place and looks in one call. parent 0: no parent. None: not set."""
    ci = rf.RfNodeCreateInfo(sType=rf.RF_STRUCTURE_TYPE_NODE_CREATE_INFO, parent=parent)
    ci.typeName, ci.typeNameLength = rf.chars(type_name)
    if classes is not None:
        ci.classes, ci.classesLength = rf.chars(classes)
    if css is not None:
        ci.style, ci.styleLength = rf.chars(css)
    if text is not None:
        ci.text, ci.textLength = rf.chars(text)
    node = rf.RfNode()
    check(lib.rfCreateNode(ctx, ctypes.byref(ci), ctypes.byref(node)))
    return node
```

```python
# from: examples/python/guide.py#py-setup
MARKUP = """
<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>
  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>
  <text id='title'>{title} ({len(files)} files)</text>
  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>
  <canvas src='plot' style='height: 60; background-color: #111317'/>
</box>
"""

def setup(ctx):
    """Load markup, style it, fill its data, and add a button made in code."""
    root = rf.RfNode()
    p, n = rf.utf8(MARKUP)
    if lib.rfLoadMarkup(ctx, p, n, ctypes.byref(root)) != rf.RF_SUCCESS:
        raise RuntimeError("markup: " + rf.last_error(lib, ctx))
    check(lib.rfSetRoot(ctx, root))

    name, css = rf.utf8("theme"), rf.utf8(".btn:hover { background-color: #454953 }")
    check(lib.rfSetStylesheet(ctx, name[0], name[1], css[0], css[1]))

    # the state is in signals: the markup reads them in braces
    rf.set_signal(lib, ctx, "title", "Hello from Python")
    rf.set_list(lib, ctx, "files", [("a", {"name": "main.py"}), ("b", {"name": "renderfi.py"})])

    # markup gives no handles to its nodes: keep the handles of nodes you make yourself
    button = make(ctx, root, "box", classes="btn")
    set_property(ctx, button, "on-click", "go")
    make(ctx, button, "text", text="Go")
    return root, button
```

```python
# from: examples/python/guide.py#py-input
def click(ctx, node):
    """Click a node like a user. Returns the names of the actions it caused."""
    check(lib.rfUpdate(ctx, 480.0, 300.0))  # input needs a layout
    r = rf.RfRect()
    check(lib.rfGetLayout(ctx, node, ctypes.byref(r)))
    e = rf.RfInputEvent()
    e.x, e.y = r.x + r.width / 2, r.y + r.height / 2
    for kind in (rf.RF_INPUT_POINTER_MOVE, rf.RF_INPUT_POINTER_DOWN, rf.RF_INPUT_POINTER_UP):
        e.type = kind
        check(lib.rfInput(ctx, ctypes.byref(e)))
    names = []
    a = rf.RfAction()
    while lib.rfNextAction(ctx, ctypes.byref(a)) == rf.RF_SUCCESS:  # RF_EMPTY when done
        names.append(ctypes.string_at(a.name, a.nameLength).decode())  # copy: valid until the next input or update
    return names
```

```python
# from: examples/python/guide.py#py-draw
def draw(ctx):
    """A canvas takes draw commands. An image takes premultiplied 0xAARRGGBB pixels."""
    cmds = (rf.RfDrawCommand * 3)()
    cmds[0].verb, cmds[0].v[0], cmds[0].v[1] = rf.RF_DRAW_VERB_MOVE_TO, 0, 50
    cmds[1].verb = rf.RF_DRAW_VERB_CUBIC_TO
    for i, v in enumerate([80, 50, 120, 5, 300, 10]):
        cmds[1].v[i] = v
    cmds[2].verb, cmds[2].color, cmds[2].v[0] = rf.RF_DRAW_VERB_STROKE, 0xFF4A8CFF, 2
    name = rf.utf8("plot")
    check(lib.rfSetDrawing(ctx, name[0], name[1], cmds, 3))
    pixels = (ctypes.c_uint32 * 4)(0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF)
    dots = rf.utf8("dots")
    check(lib.rfSetImage(ctx, dots[0], dots[1], 2, 2, pixels, 4))
```

Reading the tree: the two-call idiom, and text copied out at once.

```python
# from: examples/python/guide.py#py-tree
def query_all(ctx, selector, scope=0):
    """The nodes that match a CSS selector, with the two-call idiom: count, then fill."""
    p, n = rf.utf8(selector)
    count = ctypes.c_uint32()
    check(lib.rfQuerySelectorAll(ctx, scope, p, n, ctypes.byref(count), None))
    nodes = (rf.RfNode * count.value)()
    check(lib.rfQuerySelectorAll(ctx, scope, p, n, ctypes.byref(count), nodes))
    return list(nodes[:count.value])

def text_of(ctx, node):
    p, n = ctypes.POINTER(ctypes.c_char)(), ctypes.c_size_t()
    check(lib.rfGetText(ctx, node, ctypes.byref(p), ctypes.byref(n)))
    return ctypes.string_at(p, n.value).decode()  # copy: valid until the next text call

def read_tree(ctx):
    check(lib.rfUpdate(ctx, 480.0, 300.0))  # boxes and computed values come from the last update
    rows = query_all(ctx, "repeat > text")
    box = rf.RfNodeBox()  # extensible structs are made with their sType set
    check(lib.rfGetNodeBox(ctx, rows[0], ctypes.byref(box)))
    parent = rf.RfNode()
    check(lib.rfGetParent(ctx, rows[0], ctypes.byref(parent)))
    return [text_of(ctx, r) for r in rows], box.borderBox.y, parent.value
```

A wrapper object per node, dropped when its node is destroyed. Keep the ctypes callback object alive as long as the context.

```python
# from: examples/python/guide.py#py-life
class Wrapper:
    """The object a script host keeps for a node."""
    def __init__(self, node):
        self.node = node

wrappers = {}  # user data id -> Wrapper: keeps them alive until their node is destroyed

@rf.RfNodesDestroyedFn  # keep the ctypes callback object alive as long as the context
def nodes_destroyed(user_data, nodes, count):
    for i in range(count):
        wrappers.pop(nodes[i].userData or 0, None)  # the node is gone: drop its wrapper

def wrap(ctx, node):
    w = Wrapper(node)
    wrappers[id(w)] = w
    check(lib.rfSetNodeUserData(ctx, node, id(w)))  # a pointer-sized value: here the object's id
    return w

def wrapper_of(ctx, node):
    data = ctypes.c_void_p()
    check(lib.rfGetNodeUserData(ctx, node, ctypes.byref(data)))
    return wrappers.get(data.value or 0)
```

```python
# from: examples/python/guide.py#py-thread
def add_from_thread(ctx, parent):
    """Another thread may call the functions marked `any` in the spec. Its changes are
    queued, and applied together at the next rfUpdate on the owner thread."""
    def work():
        ci = rf.RfNodeCreateInfo(sType=rf.RF_STRUCTURE_TYPE_NODE_CREATE_INFO, parent=parent)
        ci.typeName, ci.typeNameLength = rf.chars("text")
        ci.text, ci.textLength = rf.chars("added from a worker thread")
        text = rf.RfNode()  # the handle is valid at once
        assert lib.rfCreateNode(ctx, ctypes.byref(ci), ctypes.byref(text)) == rf.RF_QUEUED
    t = threading.Thread(target=work)
    t.start()
    t.join()
```

Run: `cargo build --release -p rf-capi && python3 examples/python/guide.py`.

## Swift

`examples/swift` is a Swift package with three targets:

- `CRenderFi`: the C header as a Swift module (a module map over `include/renderfi/renderfi.h`). Every C function, struct and enum is there with its C name.
- `RenderFi`: a thin wrapper, **generated** by rf-gen (`crates/rf-gen/src/emit_swift.rs`) into `Sources/RenderFi/RenderFi.swift`, by rules and with no glue per function. Every spec enum is a Swift enum (`RfInputType` is `InputType`, `RF_INPUT_POINTER_MOVE` is `.pointerMove`, `.c` gives the C value) and flags are an `OptionSet`. `Context` owns an `RfContext` and has the methods of the group `ui`. Its parts are computed properties that give small structs: `try ui.styles.set("app", css)`. `Node` is a node handle with its context (`Node.null` is "no node"): `rfGetParent(ctx, node, &parent)` is `try node.parent()`, and a part of a node is a property (`try node.tree.addItem(...)`). `ui.node(handle)` makes a `Node` from a handle. The groups without a handle are enums: `Trace.begin(id)`. A negative `RfResult` throws `RenderFiError` with the message of `rfGetLastError`. Strings are `String`, arrays are arrays, an out value is the return value, and a callback with its `userData` is a closure that the context keeps alive. A struct with an `sType` or a string, taken by a function, is a Swift struct without the `Rf` prefix whose init takes every field as a keyword argument with a default; the function sets `sType` and copies the strings for the call: `try ui.renderToImage(RenderToImageInfo(path: "out.png", width: 560, height: 180))`. An optional byte array out is a returned `[UInt8]`. The spec's marks shape the rest: a struct result of a function that may return `RF_EMPTY` is an optional (`guard let action = try ui.nextAction() else { break }`); a handle the caller owns is a class that frees it in `deinit` (`App`, `Window`, `Owner` from `ui.engine.owners.create("tools")`); a function whose answer comes later has an `...Async` twin (`let answer = try await app.showFileDialogAsync(info)`; `nextEvent()` and `nextAction()` give the waiting calls their answers); a closure for a callback that comes off the owner thread is `@Sendable`. A function that does not fit the rules is left out with a comment: call the C function.
  `App` and `Window` own an `RfApp` and an `RfWindow`; their functions are methods without the class name (`rfSetWindowTitle` is `window.setTitle`).
- `Demo` (`Sources/Demo/main.swift`): a real window with a button that updates a text and a slider, the tree reads, and Swift objects kept as node user data (`Unmanaged.passRetained`) and released in the destroy callback.

How to run it on a Mac (no Xcode project needed):

1. Install the command line tools (`xcode-select --install`) or Xcode, and Rust (`rustup`).
2. In the renderfi folder: `cargo build --release -p rf-capi`.
3. `cd examples/swift && swift run`. A window opens; close it to end the demo. `RF_AUTOCLOSE_MS=3000 swift run` closes it after three seconds, `RF_RENDERER=cpu swift run` draws with the CPU renderer instead of Metal.

`scripts/build_swift_example.sh` does steps 2 and 3, with the linker flags rustc names. `Package.swift` lists the macOS frameworks the library needs; when a link fails on a missing symbol, compare it with `cargo rustc --release -p rf-capi --lib --crate-type staticlib -- --print native-static-libs`. To work in Xcode, open `examples/swift/Package.swift`.

On Linux the same steps work with Swift from swift.org.

## A windowed app from C, C++, Python and Swift

`rfCreateApp` connects to the window system, `rfCreateWindow` opens a window that shows a context, and `rfRun` runs the app. It is rf-app behind the C API: the GPU renderer of the OS (Metal on macOS, Direct3D 12 on Windows, Vulkan elsewhere) with the CPU renderer as the fallback, one GPU device for all windows, the screen reader bridge, the clipboard keys of text fields, and the same idle rules as a Rust app: the thread sleeps while nothing changes, and animations, animated images, tooltips and the profiler wake it in time.

The order is: the app, then a context with `rfEnableWidgets` (for `<button>`, `<slider>` and the other widgets) and its markup, then a window for the context. Each turn of `rfRun` waits for events, gives them to the windows (input becomes actions of the window's context), calls your frame callback, and then draws the windows whose picture changed. Read the actions with `rfNextAction` there, as before.

```c
// from: examples/c/window.c#c-window-app
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 12; padding: 20; background-color: #1d1f23; color: #d8dbe0'>"
    "  <text id='title' style='font-size: 20'>Hello from C</text>"
    "  <button on-click='add' style='align-self: flex-start; padding: 6 14'><text>Add one</text></button>"
    "  <text id='count'>Clicked 0 times</text>"
    "  <slider id='volume' max='100' value='25' on-change='volume' style='width: 240'/>"
    "  <text id='level'>Volume 25</text>"
    "</box>";

typedef struct { RfContext ctx; int clicks; } App;

static RfAtom atom(RfContext ctx, const char* s) { return rfIntern(ctx, s, strlen(s)); }

static RfNode node(RfContext ctx, const char* id) {
    RfNode n = 0;
    rfGetNodeById(ctx, id, strlen(id), &n);
    return n;
}

static void set_text(RfContext ctx, const char* id, const char* text) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_STRING; v.string = text; v.stringLength = strlen(text);
    rfSetProperty(ctx, node(ctx, id), atom(ctx, "text"), &v);
}

/* Called once per turn of rfRun: read the actions, change the UI. */
static RfBool32 frame(void* user, RfApp app) {
    App* a = (App*)user;
    RfAction act;
    while (rfNextAction(a->ctx, &act) == RF_SUCCESS) {
        char text[64];
        if (act.nameLength == 3 && memcmp(act.name, "add", 3) == 0) {
            snprintf(text, sizeof text, "Clicked %d times", ++a->clicks);
            set_text(a->ctx, "count", text);
        } else if (act.nameLength == 6 && memcmp(act.name, "volume", 6) == 0) {
            RfValue v;
            rfGetProperty(a->ctx, act.node, atom(a->ctx, "value"), &v);
            snprintf(text, sizeof text, "Volume %.0f", v.number[0]);
            set_text(a->ctx, "level", text);
        }
    }
    RfAppEvent e;
    while (rfNextAppEvent(app, &e) == RF_SUCCESS) {
        if (e.type == RF_APP_EVENT_RESIZED) printf("window: %ux%u at scale %.2f\n", e.width, e.height, e.scale);
    }
    return 1; /* 0 would end rfRun */
}
```

```c
// from: examples/c/window.c#c-window-main
    RfAppCreateInfo ai; memset(&ai, 0, sizeof ai);
    ai.sType = RF_STRUCTURE_TYPE_APP_CREATE_INFO;
    ai.apiVersion = RF_HEADER_VERSION;
    ai.name = "Hello"; ai.nameLength = 5;
    ai.id = "org.renderfi.hello"; ai.idLength = 18;
    ai.renderer = RF_RENDERER_PREFERENCE_AUTO;
    RfApp app;
    CHECK(rfCreateApp(&ai, &app));

    RfContextCreateInfo ci = { RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_HEADER_VERSION, 0, 1 };
    RfContext ctx;
    CHECK(rfCreateContext(&ci, &ctx));
    CHECK(rfEnableWidgets(ctx)); /* <button>, <slider>, <select>, <tree-view>, ... */
    RfNode root;
    CHECK(rfLoadMarkup(ctx, MARKUP, strlen(MARKUP), &root));
    CHECK(rfSetRoot(ctx, root));

    RfWindowCreateInfo wi; memset(&wi, 0, sizeof wi);
    wi.sType = RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO;
    wi.context = ctx;
    wi.title = "renderfi from C"; wi.titleLength = strlen(wi.title);
    wi.width = 480; wi.height = 320;
    wi.resizable = 1; wi.decorations = 1;
    wi.quitOnClose = 1; /* the close button ends rfRun */
    RfWindow window;
    CHECK(rfCreateWindow(app, &wi, &window));
    RfWindowState st; memset(&st, 0, sizeof st);
    st.sType = RF_STRUCTURE_TYPE_WINDOW_STATE;
    CHECK(rfGetWindowState(window, &st));
    printf("window open, drawn by the %s\n", st.gpu ? "GPU" : "CPU");

    App a = { ctx, 0 };
    CHECK(rfRun(app, frame, &a)); /* sleeps while nothing changes */

    rfDestroyWindow(window);
    rfDestroyContext(ctx);
    rfDestroyApp(app);
```

Build and run it: `scripts/build_c_example.sh window` (Windows: `scripts\build_c_example.cmd window`; `RF_AUTOCLOSE_MS=2000` closes it after two seconds). On macOS link `-framework AppKit -framework Metal -framework QuartzCore` and the others that `--print native-static-libs` lists.

| create info | what |
|---|---|
| `RfAppCreateInfo` | `name`, `id` (the Wayland app id, the X11 class), `version`, `renderer` (`RF_RENDERER_PREFERENCE_AUTO`, `GPU` or `CPU`), `flags`: `RF_APP_HEADLESS_BIT` (invisible windows for tests) |
| `RfWindowCreateInfo` | `context`, `title`, `width`, `height`, `minWidth`, `minHeight`, `resizable`, `decorations`, `transparent` and `material` (see below), `quitOnClose` (the close button ends `rfRun`), `acceptFileDrops`, and for a popup (a menu that may reach out of its window) `parent`, `anchor` and `grab` |

**Transparent windows.** With `transparent` the parts of the window that the UI leaves clear show the desktop: give the root a background with alpha. `material` (an `RfWindowMaterial`: `NONE`, `BLUR`, `MICA`, `ACRYLIC`, `VIBRANCY`) asks the OS to draw something behind those parts, and `rfSetWindowMaterial` changes it later. Each system has only some materials and gives the closest one, or none. `rfGetWindowState` tells what the window got: `transparent` and `material`. A root node with the CSS property `window-material` asks for a material too.

**Window events** come from `rfNextAppEvent` as `RfAppEvent`s, in the frame callback or after `rfPollEvents`: `RF_APP_EVENT_CLOSE_REQUESTED` (the window stays until `rfDestroyWindow`), `RESIZED`, `SCALE_CHANGED`, `FOCUS_CHANGED`, `APPEARANCE_CHANGED` (dark mode, accent colour, reduced motion, high contrast), `FILE_DROP` (files dropped where no node takes them, with `acceptFileDrops`), `OPEN_URLS` and `REOPEN` (what the OS asks of the app), `CLIPBOARD_TEXT`, `FILES_CHOSEN` and `REQUEST_FAILED`. `text` holds the paths, URLs or clipboard text, one per line; it is valid until the next call.

**Services.** Text fields, rich text, the code editor and the data grid copy, cut and paste by themselves, with the keys of the platform (Cmd+C, X, V on macOS; Ctrl+C, X, V, Ctrl+Insert, Shift+Insert and Shift+Delete on Windows and Linux; see [the app loop](app-loop.md#clipboard)), the edit menu on a right click (with `rfEnableWidgets`), and on Linux the primary selection and a middle click; a screen reader's copy and paste work too. An app that handles these keys itself calls `rfSetClipboardKeys(ctx, 0)`. `rfSetClipboardText` puts the app's own text on the clipboard; `rfRequestClipboardText` asks for it, and the text comes as `RF_APP_EVENT_CLIPBOARD_TEXT`. `rfShowFileDialog` opens the system's file dialog without waiting (`RfFileDialogInfo`: `type`, `parent`, `title`, `filters` as lines like `Images|*.png;*.jpg`, `folder`, `name`, `acceptLabel`) and returns a request id; the answer is `RF_APP_EVENT_FILES_CHOSEN` with that id. `rfOpenUrl` opens a link in the user's browser.

**Developer tools.** `rfInstallTools(ctx, NULL)` puts the profiler (Ctrl+Shift+P), the inspector (Ctrl+Shift+I, Ctrl+Shift+C picks), the layout editor (Ctrl+Shift+E) and the inspection protocol into a context. That is the only call: the windows that show the context give the tools their keys, turns and pictures in `rfRun` and in a loop of `rfPollEvents` and `rfRenderWindow`, and open their own windows. To choose, pass an `RfToolsInfo`: `flags` (`RF_TOOL_PROFILER_BIT`, `RF_TOOL_INSPECTOR_BIT`, `RF_TOOL_EDITOR_BIT`; 0 means all), `protocol` (`RF_INSPECT_PROTOCOL_LOCAL_ONLY`, the default, opens the socket in debug builds only; `OFF`; `LOCAL_ONLY_IN_RELEASE` for an app that asks the user first) and `appName`. With `RF_TOOLS=1` in the environment the tools come in without the call. A library built without the `tools` feature returns `RF_ERROR_FEATURE_NOT_PRESENT`. C++, Python and AngelScript have it as `ui.tools.install()`. See [Inspecting a running app](inspecting.md).

**Your own loop.** A game engine or a REPL that owns the loop calls `rfPollEvents(app, timeoutNs)` (0: do not wait) and then `rfRenderWindow(window)` for each window. `rfPollEvents` never sleeps longer than the windows need, and returns `RF_EMPTY` once the app should end.

**Threads.** Every app and window function is `owner`: only the thread that made the app calls it, and the contexts the windows show must be owned by it too. On macOS that thread must be the main thread (`rfCreateApp` returns `RF_ERROR_WRONG_THREAD` otherwise). `rfWakeApp` and `rfQuit` work from any thread: a worker that changed a context (its calls are queued) wakes the loop so the change is drawn. Inside the frame callback every function works except `rfRun` and `rfPollEvents` (`RF_ERROR_BUSY`); while the app hands out events or draws, an engine callback (a native widget, the destroy callback) gets `RF_ERROR_BUSY` from app and window functions, and from the `owner` functions of the context that the window shows. The destroy functions are the exception: they wait (see [Destroy inside a callback](#rules-of-the-api)).

**Lifetimes.** Destroy windows before their app, and a context after its window. Destroying a context closes its window (the handle stays valid for `rfDestroyWindow`); `rfDestroyApp` destroys the windows still open. The usual answer to `RF_APP_EVENT_CLOSE_REQUESTED` is `rfDestroyWindow(event.window)`: the events of that window that still wait are dropped with it, so the loop over `rfNextAppEvent` can go on. `rfDestroyApp` in the frame callback is allowed: `rfRun` returns, and then the app is gone.

**A render thread that fails.** With `RF_RENDER_THREAD=1` a bug in the renderer (or in a target renderer of the app) is caught on the render thread. That frame is not shown, the error goes to stderr (`render failed: the render thread panicked: ...`), and the next frame is drawn in full. The window does not freeze.

In C++ `rf::App` and `rf::Window` own their handles, and `run` takes a lambda:

```cpp
// from: examples/cpp/window.cpp#cpp-window
static const char* MARKUP = R"(
<box style='flex-direction: column; gap: 12; padding: 20; background-color: #1d1f23; color: #d8dbe0'>
  <text style='font-size: 20'>Hello from C++</text>
  <button on-click='add' style='align-self: flex-start; padding: 6 14'><text>Add one</text></button>
  <text id='count'>Clicked 0 times</text>
  <slider id='volume' max='100' value='25' on-change='volume' style='width: 240'/>
  <text id='level'>Volume 25</text>
</box>)";

int main() {
    try {
        rf::App app("Hello", "org.renderfi.hello");
        rf::Context ui;
        ui.enableWidgets();  // <button>, <slider>, <select>, <tree-view>, ...
        ui.setRoot(ui.loadMarkup(MARKUP));
        rf::Window window = app.window(ui, "renderfi from C++", 480, 320);
        std::printf("window open, drawn by the %s\n", window.getState().gpu ? "GPU" : "CPU");

        auto set_text = [&](const char* id, const std::string& text) {
            RfValue v = rf::value(text);
            ui.setProperty(ui.getNodeById(id), ui.atom("text"), &v);
        };
        int clicks = 0;
        app.run([&] {  // once per turn of the loop; it sleeps while nothing changes
            RfAction a{};
            a.sType = RF_STRUCTURE_TYPE_ACTION;
            while (rfNextAction(ui.handle(), &a) == RF_SUCCESS) {
                std::string_view name(a.name, a.nameLength);
                if (name == "add") {
                    set_text("count", "Clicked " + std::to_string(++clicks) + " times");
                } else if (name == "volume") {
                    RfValue v = ui.getProperty(a.node, ui.atom("value"));
                    set_text("level", "Volume " + std::to_string(static_cast<int>(v.number[0])));
                }
            }
            return true;  // false ends run()
        });
    } catch (const rf::Error& e) {
        std::fprintf(stderr, "%s\n", e.what());
        return 1;
    }
    return 0;
}
```

In Python the callback is a `ctypes` function that must stay alive while `rfRun` runs. `rf.chars("text")` fills the string fields of a create info:

```python
# from: examples/python/window.py#py-window
MARKUP = """
<box style='flex-direction: column; gap: 12; padding: 20; background-color: #1d1f23; color: #d8dbe0'>
  <text style='font-size: 20'>Hello from Python</text>
  <button id='add' on-click='add' style='align-self: flex-start; padding: 6 14'><text>Add one</text></button>
  <text id='count'>Clicked 0 times</text>
  <slider id='volume' max='100' value='25' on-change='volume' style='width: 240'/>
  <text id='level'>Volume 25</text>
</box>
"""


def make_app(headless=False):
    # sType is set; a str sets the pointer and the length of name
    info = rf.RfAppCreateInfo(apiVersion=rf.RF_HEADER_VERSION, name="Hello", renderer=rf.RF_RENDERER_PREFERENCE_AUTO,
                              flags=rf.RF_APP_HEADLESS_BIT if headless else 0)
    app = rf.RfApp()
    check(lib.rfCreateApp(ctypes.byref(info), ctypes.byref(app)))
    return app


def make_ui():
    ci = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, loadDefaultFonts=1)
    ctx = rf.RfContext()
    check(lib.rfCreateContext(ctypes.byref(ci), ctypes.byref(ctx)))
    check(lib.rfEnableWidgets(ctx))  # <button>, <slider>, <select>, <tree-view>, ...
    root = rf.RfNode()
    p, n = rf.utf8(MARKUP)
    check(lib.rfLoadMarkup(ctx, p, n, ctypes.byref(root)))
    check(lib.rfSetRoot(ctx, root))
    return ctx


def make_window(app, ctx):
    # quitOnClose: the close button ends rfRun
    wi = rf.RfWindowCreateInfo(context=ctx, title="renderfi from Python", width=480, height=320, resizable=1, decorations=1, quitOnClose=1)
    window = rf.RfWindow()
    check(lib.rfCreateWindow(app, ctypes.byref(wi), ctypes.byref(window)))
    return window


def node(ctx, id):
    n = rf.RfNode()
    p, size = rf.utf8(id)
    check(lib.rfGetNodeById(ctx, p, size, ctypes.byref(n)))
    return n


def set_text(ctx, id, text):
    v = rf.string_value(text)
    check(lib.rfSetProperty(ctx, node(ctx, id), rf.atom(lib, ctx, "text"), ctypes.byref(v)))


class Counter:
    """What the frame callback does: the actions change the UI."""

    def __init__(self, ctx):
        self.ctx, self.clicks = ctx, 0

    def handle_actions(self):
        a = rf.RfAction()
        while lib.rfNextAction(self.ctx, ctypes.byref(a)) == rf.RF_SUCCESS:
            name = ctypes.string_at(a.name, a.nameLength).decode()
            if name == "add":
                self.clicks += 1
                set_text(self.ctx, "count", f"Clicked {self.clicks} times")
            elif name == "volume":
                v = rf.RfValue()
                check(lib.rfGetProperty(self.ctx, a.node, rf.atom(lib, self.ctx, "value"), ctypes.byref(v)))
                set_text(self.ctx, "level", f"Volume {v.number[0]:.0f}")


def main():
    app = make_app()
    ctx = make_ui()
    window = make_window(app, ctx)
    counter = Counter(ctx)
    # keep the ctypes callback alive while rfRun may call it
    frame = rf.RfFrameFn(lambda user, app: (counter.handle_actions(), 1)[1])
    check(lib.rfRun(app, frame, None))  # sleeps while nothing changes
    lib.rfDestroyWindow(window)
    lib.rfDestroyContext(ctx)
    lib.rfDestroyApp(app)
```

`python3 examples/python/window.py --test` drives the same app on the headless backend (`RF_APP_HEADLESS_BIT`); `scripts/check_guide.sh` runs it. In Swift, `App(name:)`, `app.window(ui, title:)` and `app.run { ... }` do the same (see `examples/swift`, above).

## Binding rules

Script languages (AngelScript today) get bindings generated from the same spec; see [scripting.md](scripting.md).

The generator (`rf-gen`) enforces these rules, so that **every** language can bind the API:

- No unions, no varargs, no bitfields, no structs passed by value.
- Fixed-width integers. Enums are `int32_t`. Flags are `uint32_t` (Vulkan style: a `FlagBits` enum plus a `Flags` typedef).
- Strings are UTF-8 pointer plus length, never NUL-terminated by contract.
- Every parameter is marked in, out or inout, and optional where it can be null. Arrays say which parameter holds their length (`len=`). Everything a function gives back says how long it lives and who frees it (the marks below).
- Every struct that can grow starts with `sType` and `pNext`. Enum values from `RF_EXTENSION_ENUM_BASE` up are kept for extensions.
- Errors are only result codes. Panics are caught at the boundary and become `RF_ERROR_INTERNAL`.
- Handles: contexts are opaque pointers. Nodes are 64-bit generational ids: safe to store in any language, and a destroyed node's handle stays invalid forever.
- Few callbacks, all with `void* userData`: native widgets (the engine calls them during layout and paint) and the destroy callback (batched, at the end of `rfUpdate`). Everything else is input in, actions out, so a script never runs in the middle of a frame.
- Properties are generic (`rfSetProperty` with an atom), not one function per property. New widgets and properties are new reflection entries, so the ABI barely changes between versions.

### Binding marks in the spec

The spec says, with a few marks, what a binding would otherwise have to guess from names or doc text. rf-gen refuses a spec where a mark is missing or does not fit, and its error names the function, the parameter and the mark to add, for example:

```text
rf-gen: spec/renderfi.rfspec: rfDumpTree(pText): an out pointer given back needs its lifetime: add life=next|callback|change|context|static|borrowed
```

Every emitter reads the marks; none guesses.

| mark | where | what it says |
|---|---|---|
| `own=caller destroy=<fn>` | `handle` line | The caller owns the handle and frees it with `fn` (`RfContext`, `RfApp`, `RfWindow`, `RfOwner`). The destroy function takes the handle, or a dispatchable parent handle and then the handle (`rfDestroyOwner(context, owner)`). |
| `own=callback` | `handle` line | The handle is lent to a callback and is valid only until it returns (`RfWidget`, `RfPainter`, `RfTextLayout`). |
| `own=weak` | `handle` line | A generational id (`RfNode`). A stale one gives an error, never a crash, so it can be kept anywhere. |
| `destroy=<fn>` | out parameter | The function makes a new handle and gives it to the caller, who frees it with `fn`. Must match the handle's `destroy=`. |
| `life=next` | out parameter | Valid until the next call of the same function (for the `Next` functions: until the next event is taken). |
| `life=callback` | out parameter | Valid until the running callback returns. Required for handles that are `own=callback`. |
| `life=change` | out parameter | Valid until what it describes changes (the node, the tree, the next update). |
| `life=context`, `life=static` | out parameter | Valid as long as the context, or as long as the process. |
| `life=borrowed` | out parameter | Lent: someone else owns it and frees it (`rfSetCurrentOwner`'s previous owner). |
| `optional` | parameter | In: may be NULL (or 0). Out: the caller may pass NULL. |
| `nullable` | out parameter, struct field, return | NULL (or the null handle) can come back, or NULL has a meaning of its own (none, the default) that differs from an empty value. A function that returns a pointer, a dispatchable handle or a callback says `nullable` or `nonnull` after the type: `fn rfGetProcAddress -> RfVoidFunction nullable`. |
| `empty` | `fn` line | The function may return `RF_EMPTY`: nothing to give back. |
| `thread=owner\|any\|worker` | `callback` line | The thread the library calls it on: the context's owner thread, any thread, or a library worker or render thread. |
| `reenter=all\|limited\|none` | `callback` line | May the callback call the library: any function of its thread, only some (its doc says which; the others return `RF_ERROR_BUSY`), or none. A callback off the owner thread cannot be `reenter=all`. |
| `async=app-event\|action key=<param>:<field> done=<EVENT> fail=<EVENT>` | `fn` line | The answer comes later, as an `RfAppEvent` or an `RfAction` whose `<field>` equals the value of `<param>`. `done` names the event type of the answer, `fail` the one of a failure; one of them may be left out. |

What rf-gen checks:

- Every out parameter that gives back a pointer (`T**`), a handle that is not weak, or a struct holding pointers has `life=` or `destroy=`; a plain value has neither.
- A function whose doc mentions `RF_EMPTY` is marked `empty`, and `empty` needs an `RfResult` return. Its single out handle or pointer is `nullable` (node 0 with `RF_EMPTY`).
- A pointer-like field or out parameter whose doc says NULL is `nullable`; `nullable` is only on pointers, handles and callbacks.
- Every callback says `thread=` and `reenter=`.
- A function that gives a request id (`out uint64_t* pRequest`) is `async=`, and the event values, the key parameter and the event field exist and match in type.
- A string's length comes right after it, and the count of the two-call idiom right before its array, so every binding pairs them the same way.

What the bindings make of the marks:

| mark | C, Rust | C++ | Python | Swift | AngelScript |
|---|---|---|---|---|---|
| `own=caller` + `destroy=` | in the doc | a move-only class that frees the handle in its destructor (`rf::App`, `rf::Window`, `rf::Owner`) | `create_app(lib, info)` and friends return an `Owned`: `with ... as app:` frees it | a class with `deinit` (`App`, `Window`, `Owner`) | made and freed by the host only |
| `own=callback` | in the doc | a small class around the handle | a wrapper valid during the callback | not wrapped | checked on every call; a stale one throws a script exception |
| `life=` | in the doc | in the method's doc (`string_view` results point into library memory) | copy the result before the next call | strings and arrays are copied | strings and arrays are copied |
| `empty` | in the doc | a struct result is `std::optional` | `next_action(lib, ctx)` and friends return `None` | a struct result is an optional (`nil`) | returns `bool`, outs as `&out`; a single node or string is returned (0 or "") |
| `nullable` | in the doc | `nullptr` / node 0 | `None` | `String?` for a string field | an empty string is NULL |
| `thread=` | in the doc | in the doc | in the doc | a closure for a callback off the owner thread is `@Sendable` | a function whose callback comes off the owner thread is not bound |
| `async=` | in the doc | `rf::Pending`: methods return a `std::future`; `pending.feed(event)` for each event taken | `rf.Pending()`: methods return a future (an asyncio future inside a running loop); `pending.feed(event)` | `...Async` methods (`try await app.showFileDialogAsync(info)`); `nextEvent()` and `nextAction()` feed them | not bound as awaitables (AngelScript has none): read the event |

**Binding another language.** Three ways, from least to most work:

1. Load `docs/api.json` (or call `rfGetSchemaJson`) at run time. It lists every function with parameters, directions and thread rules, every struct, enum and built-in type with all properties. A dynamic language can generate its calls from it.
2. Use the C header with the language's FFI.
3. Add an emitter to `crates/rf-gen`. It reads the shared model (`crates/rf-gen/src/model.rs`: types, parameter shapes and marks) and maps it to the language; see [scripting.md](scripting.md#adding-another-language). The spec is the input, so the new binding is complete from the first run.

At run time, any language can discover the node types, their properties and the events they send: `rfEnumerateTypes`, `rfGetTypeInfo`, `rfGetPropertyInfo`, `rfGetEventInfo` (base-type entries first). This is how tools, inspectors and AI find out what exists.
