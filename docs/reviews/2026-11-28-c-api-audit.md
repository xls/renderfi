# C API audit: can a full app be written through the C API?

Date: 2026-11-28. Question: can an app like the modeler (`apps/modeler`, Rust) be written through the C API alone, so that a script host (AngelScript first, later Lua, C#, TypeScript, each a generated rf-gen emitter) can build any UI? The core must stay script-agnostic: it only offers binding capabilities.

Method: read the modeler, rf-widgets, rf-timeline, rf-app, rf-app-kit and `crates/rf-capi`, then fill the most important gaps. The spec grew from 205 to 251 functions. Everything new is in rf-capi, rf-widgets or rf-app, except one field in the core (`schema::Field::editor`).

## 1. Coverage

"Before" is master at the start of this work, "now" is this branch. Full: everything the modeler uses is reachable. Partly: the common path works, something named in the notes does not.

| Feature | Before | Now | How from C, and what is still missing |
|---|---|---|---|
| Docking | no | **full** | `rfDockAttach`, `rfDockSaveLayout`, `rfDockRestoreLayout`, `rfDockMovePanel` (also adds a new panel), `rfDockRemovePanel`, `rfDockActivatePanel`, `rfDockToggleMaximize`. `rfEnableWidgets` now registers the dock types (before, `<dock>` could not even be loaded from C). |
| Menus, menu bar | full | full | Markup (`menu-bar`, `menu`, `menu-item on-click shortcut checked disabled`). |
| Toolbars | full | full | Markup and the `checked` property. |
| Commands and shortcuts | partly | full | A `menu-item` with `shortcut` fires its `on-click` from anywhere in the tree, also inside a hidden `context-menu`. That is the global shortcut mechanism; no second registry was added. Keys of a native widget (a 3D view) come through its event callback. |
| Context menus | partly | full | `rfOpenContextMenu` (before, there was no way to open one). |
| Timeline (rf-timeline) | no | **no** | rf-capi does not link rf-timeline. Next step: register it like the dock (a model API like `rfTree*`). |
| Node graph | no | partly | `rfEnableWidgets` registers `node-graph`; the graph is the `src` text property and edits come as emit actions with a text payload. No typed model functions. |
| Tree view | full | full | `rfTree*`. Missing: start an inline rename from code. |
| Data grid | partly | full | `rfDataGridSetData` (columns from `RfGridColumn`, rows from `RfRow`), `rfDataGridSetCell`, `rfDataGridGetCell`, `rfDataGridGetDataRow`, `rfDataGridNextEvent`, `rfDataGridGetSelection`, `rfDataGridPaste`. Missing: set sort, scroll and column widths from code; append rows without setting all. |
| Property grid | partly | full | Schemas (`rfSetPropertySchema`) existed. New: `rfPropertyGridSetValues` (several objects, mixed values), `rfPropertyGridNextEvent` (field, component, value, old value, commit), `rfPropertyGridPaste`, and `RfPropertyField.editor`: any node type as the editor of a field. |
| Dialogs | full | full | Markup and the `open` property; `on-close` now says its event name (`RfAction.eventName`). |
| File dialogs | full | full | `rfShowFileDialog`. Desktop notifications: no. |
| Toasts | no | full | `rfShowToast` (with an action button), `rfDismissToast`. |
| GPU render targets | partly | full | `rfCreateTarget` existed. New: `rfSetTargetScene` with `rfCreateMesh` (the built-in 3D pipeline, GPU or CPU), `rfSetTargetRenderer` with `RfTargetPass` (the native Vulkan, Direct3D 12, Metal or WebGPU handles), `rfMarkTargetDirty`. Missing: reading target pixels back (GPU picking), textures in scenes. |
| 3D viewport and gizmo | partly | partly | A native widget (`rfRegisterType` + paint and event callbacks) shows a target and draws gizmo overlays; scenes come from `rfSetTargetScene`. GPU picking is missing (see above); picking on the CPU in app code works. |
| Undo | no | full | `rfUndoPush` (callback, user data, free callback, merge key), `rfUndo`, `rfRedo`, `rfUndoSeal`, `rfUndoBeginGroup`/`EndGroup`, `rfUndoSetClean`, `rfUndoClear`, `rfUndoGetState` (labels for the Edit menu). Built on rf-app-kit. |
| Native widget parts | full | full | `rfDumpParts`, `rfSetPartProperty`, the inspect callbacks. |
| Tool host, inspector | partly | partly | `RF_APP_PROFILER_BIT` gives the profiler. The inspector and the `rf-inspect` endpoint have no C switch. |
| Components | full | full | `rfLoadComponents`, `rfEnumerateComponents`. |
| Styles and themes | full | full | Named stylesheets replace in place. Skin presets have no C function (give the CSS text). |
| Animations | full | full | CSS transitions and keyframes. No play/pause API (none in Rust either): change a class. |
| Timers | partly | full | `rfSetTimer`, `rfCancelTimer`: an `RF_ACTION_TIMER` action; `rfRun` wakes up for it. |
| Clipboard | full | full | `rfSetClipboardText`, `rfRequestClipboardText`. |
| Drag and drop | partly | partly | In-app drags and drops from other apps work. Drag out to other apps (`rf_app::start_drag_out`) has no C function. |
| Windows | full | full | `rfCreateWindow` and the window functions, popups through `parent`. |
| Languages | partly | full | `rfUseLanguage` switches between loaded tables. |

A bug that made events unreadable from C is fixed: every action event the engine does not know (`preview`, `browse`, `close`, `cell-edit`, ...) came as `RF_ACTION_EMIT` with its name lost. `RfAction.eventName` now carries it.

## 2. Mechanisms for editor plugins

The use case: a Godot-like game editor on renderfi, where studios write editor plugins in a script language. All of it is in `crates/rf-capi/src/owner.rs` and `native.rs`. The cost when unused is one branch per registration call while no owner is current, and nothing per frame while no budget is set.

**Owners (registration scopes).** `rfCreateOwner`, `rfSetCurrentOwner` (allowed inside callbacks, so a host can set it around each call into a plugin), `rfDestroyOwner`. While an owner is current, rf-capi notes what is registered: nodes (`rfCreateNode`, `rfLoadMarkup(File)`, `rfApplyCommands`), types, components, stylesheets, property schemas, images, drawings, render targets, meshes and timers. Dock panels, menu items and their shortcuts are nodes, so they are covered. Destroying the owner removes it all with the same calls an app would make: dock panels leave their dock first, nodes of its types are destroyed, and the types stay known but retired (no callbacks) because type ids are never reused. The engine knows nothing about owners.

**Hot reload that keeps state.** `rfBeginOwnerReload` marks the owner's named registrations old; the new code registers again; `rfEndOwnerReload` removes what is still old. A type registered again keeps its id, and its existing nodes keep their instances and get the new callbacks (one atomic load per callback sees the new table). Nodes are never marked: the plugin finds its panels again with `rfGetNodeById`, so scroll positions, dock places and widget state survive.

**Fault isolation.** A script host catches its script's exception in the callback trampoline and calls `rfWidgetFail`: the node gets no more callbacks (it draws nothing) until the type is registered again, and an error diagnostic names the owner, the node, the type and the callback. Hosts add their own errors (file and line) with `rfReportDiagnostic`; apps read them with `rfNextDiagnostic` (the last 256 are kept). A failing undo callback becomes a diagnostic too. Native code that crashes cannot be caught by any library; that is the host's sandbox (or WebAssembly's).

**Time budget.** `rfSetOwnerBudget` times each callback into the owner's native widget types and adds a warning diagnostic when one takes longer. It reports, it does not stop: native code cannot be stopped from outside, and script VMs (AngelScript's line callback, QuickJS's interrupt handler) stop their own runaway scripts.

**Reflection-driven property editing.** A script describes its type as an `RfPropertyField` array (`rfSetPropertySchema`), shows values with `rfPropertyGridSetValues`, and gets edits as `RfPropertyEvent`s (with `commit`, so a drag is one undo step pushed with `rfUndoPush`). A custom editor per field is any registered node type with `value` and `on-change` properties: `RfPropertyField.editor`. A plugin's editor is a native widget type it registered, so it is removed with the plugin.

**Capability lists per owner: skipped.** A list in the core would need a check in every registration function and in every tree call, which is not zero cost, and it would still not be a sandbox: only the host knows which functions a script reaches, so the host must check at its binding layer anyway. The core already stores capability names where they matter for safety, per untrusted document (`DocumentPolicy::capabilities`, docs/scripting.md item 11). Recommended instead: tag functions in the spec with capability names later, and let each generated host check them in its glue.

## 3. Gaps left (in order of value)

1. Timeline from C (rf-timeline is not linked by rf-capi).
2. Reading render target pixels back (GPU picking) and textures in 3D scenes.
3. Inspector and `rf-inspect` endpoint switch for C apps; drag out to other apps; desktop notifications.
4. Typed node graph model functions; data grid sort, scroll and widths from code; tree inline rename.
5. Undo steps do not belong to owners: a plugin clears its own steps (`rfUndoClear` clears all) before it goes.

## 4. Generating an AngelScript binding (plan for the emitter)

The emitter is a new `crates/rf-gen/src/emit_angelscript.rs` that writes C++ registration code (`RegisterObjectType`, `RegisterObjectMethod`, `RegisterGlobalFunction`, `RegisterFuncdef`) plus small C++ glue per function. The core does not change.

| Spec item | AngelScript |
|---|---|
| Dispatchable handles (`RfContext`, `RfWindow`) | Reference types without refcounting from the script (`asOBJ_REF | asOBJ_NOCOUNT`), owned by the host. Callback handles (`RfWidget`, `RfPainter`, ...) the same, valid only during the callback, as the spec says. |
| `u64` handles (`RfNode`, `RfOwner`) | Value types (`asOBJ_VALUE | asOBJ_POD`) wrapping `uint64`. A stale node gives an error code, never a crash, so scripts may keep them. |
| Methods | Functions whose first parameter is a handle become methods of that handle's type (`ctx.createNode(...)`); the prefix is cut as the C++ and Swift emitters already do. |
| Strings in | `const string &in`; the glue passes `data()` and `size()` to the `p` + `len=` pair. |
| Strings out | `out const char** p len=pLength` (now marked on every such function) becomes a returned `string`, copied at once, so lifetimes never reach the script. |
| Arrays in | `const array<T>@` for `p` + `len=` pairs; arrays of structs map to `array<RfX>`. |
| Two-call idiom (`inout uint32_t* pCount` + `out T* p len=pCount optional`) | One script function returning `array<T>@`; the glue calls twice. The C++ and Swift emitters already detect this shape. |
| Out parameters | The last non-optional `out` pointer becomes the return value when the C result is only success or failure; otherwise `&out` parameters. |
| Result codes | Negative codes throw a script exception with `rfGetLastError`'s text (`asIScriptContext::SetException`); `RF_EMPTY`, `RF_INCOMPLETE`, `RF_QUEUED` are returned as an enum value or a `bool` for "has next" functions (`rfNextAction`, `rfNextDiagnostic`, the `Next*Event` functions). |
| Callbacks | `callback` blocks become `funcdef`s. A C callback parameter is followed by its `void* userData` (now checked by rf-gen), so the glue passes a heap object with the script function (and its object for delegates) as user data, and one static trampoline per callback type calls it. The trampoline catches script exceptions and calls `rfWidgetFail` or `rfReportDiagnostic`. |
| Structs with `sType` | Value types with a constructor that sets `sType`; `pNext` is hidden (chains are built by the glue for the few cases that need them, like `RfNativeWidgetInfo`). |
| Enums, flags | `RegisterEnum`; flags as `uint` with named constants. |
| Threads | Only `free` and `owner` functions are exposed to scripts first; `any` functions too, since they queue off the owner thread. |

Spec features that made generation hard, and what was done:

- **Returned strings had no link to their length.** Fixed: `out const char** pX len=pLength` on all 13 functions, and rf-gen refuses a returned string without `len=`.
- **String fields of structs are paired with their length only by name.** Now checked: rf-gen refuses a `const char*` field that is not followed by `size_t <name>Length`, unless its doc says it is NUL terminated (the two reflection docs).
- **Callbacks and their user data were paired only by habit.** Now checked: a callback parameter is followed by a `void* ...userData` parameter, or shares one given before it (`rfUndoPush`'s free callback).
- **The lifetime of returned pointers is in doc text only** ("valid until the next rfDumpTree"). Not fixed: copying at once in the glue makes it irrelevant for scripts. A `lifetime=` token would help C++ wrappers that want views; add it when an emitter needs it.
- **Ownership of handles** (which function destroys what) follows the `rfCreateX` / `rfDestroyX` names. Not marked: a `destroy=` token on `handle` lines would let garbage-collected languages (C#) release handles; cheap to add with that emitter.
- **Nullable pointers** are marked `optional` on parameters, but not on struct fields. Fine for now: struct fields document "NULL: ..." and the glue zeroes structs.
