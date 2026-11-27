# ABI changes

Every change of `spec/renderfi.abi` (a struct size or offset, an enum value,
a function signature) needs a new version in the `api` line of
`spec/renderfi.rfspec` and a section here that says what changed. rf-gen
refuses to write the manifest without both, and `cargo test -p rf-gen`
fails when the manifest is stale.

While the major version is 0, a new minor version may break callers: a
context accepts only callers written for the same 0.minor. From 1.0 on, a
minor version only adds (functions, enum values, struct types behind
`pNext`), and a break needs a new major version.

## 0.2.11

Adds (callers of 0.2.0 to 0.2.10 keep working):

- `RF_KEY_INSERT` (16): the Insert key. Ctrl+Insert copies and
  Shift+Insert pastes in text fields and the code editor on Windows and
  Linux.
- `rfSetClipboardKeys`: copy, cut and paste now work by themselves in
  text fields, rich text and the code editor (in the `rfRun` and
  `rfPollEvents` loops), with the keys of the platform, a right-click
  menu, and the primary selection on Linux. An app that copies and
  pastes for itself turns this off. Note: an app that answered
  `RF_CODE_EVENT_PASTE` with `rfRequestClipboardText` would now paste
  twice; drop that code or call `rfSetClipboardKeys(ctx, 0)`.

## 0.2.10

Adds (callers of 0.2.0 to 0.2.9 keep working):

- Parts of native widgets for tools (the inspector, `rf-inspect`, tests):
  the struct `RfNativeWidgetInspectInfo`, chained to
  `RfNativeWidgetInfo.pNext`, with two new callbacks: `inspect`
  (`RfWidgetInspectFn`) and `setPart` (`RfWidgetSetPartFn`).
  `RfNativeWidgetInfo` itself does not change, so a widget built for an
  older version keeps working: without the new struct its parts are the
  nodes of its access callback.
- The handle `RfInspectBuilder` and its functions `rfInspectBegin`,
  `rfInspectEnd`, `rfInspectSetLabel`, `rfInspectSetState`
  (`RfPartStateFlags`), `rfInspectAddProperty`, `rfInspectAddChoice`,
  `rfInspectAddVariable`, `rfInspectSetAccessId`.
- `rfWidgetSetPartError`: the setPart callback says why a change failed.
- `rfDumpParts` and `rfSetPartProperty`: an app or a test reads the parts
  of a node and changes a property of a part, as a tool does.
- New `RfStructureType` value 32.

## 0.2.9

Adds (callers of 0.2.0 to 0.2.8 keep working):

- `RF_ERROR_FEATURE_NOT_PRESENT` (-14): the library was built without the
  Cargo feature a function needs (a slim build, see
  docs/guide/slim-builds.md). The function is still exported; it returns
  this code.
- `rfGetFeatures` and `RfFeatureFlags`: the parts this build has
  (widgets, code editor, language servers, tools, accessibility, sandbox,
  components, HTML preset, inspect, animations, bidi, colour emoji, system
  fonts, bundled fonts, and each image decoder).
- The functions of the widgets, the code editor, language servers, the
  sandbox, components and the accessibility dump are marked with their
  feature in the header (`[feature: ...]`) and in docs/api.json.

## 0.2.8

Adds (callers of 0.2.0 to 0.2.7 keep working):

- `RfLengthUnit` values 13 to 15: `MIN_CONTENT`, `MAX_CONTENT` and
  `FIT_CONTENT`, the sizes a box takes from its content.

## 0.2.7

Adds (callers of 0.2.0 to 0.2.6 keep working):

- `RfLengthUnit` values 4 to 12 for the web's length units: `EM`, `REM`,
  `VW`, `VH`, `VMIN`, `VMAX`, `CH`, `EX`, and `EXPR` (a math expression such
  as `min(100%, 40rem)`; to set one, pass the CSS text as a
  string value). A length property can now come back with one of
  these when the app or a stylesheet set it so.

## 0.2.6

Adds only (callers of 0.2.0 to 0.2.5 keep working):

- Data grids: `rfDataGridSetColumnTemplate` makes the cells of a column
  real nodes (a component or a widget) with props from the row.
- The node types `grid-template` and `grid-cell` (property tables, not
  the ABI).

## 0.2.5

Adds (callers of 0.2.0 to 0.2.4 keep working):

- Documents that are not trusted: `rfLoadDocument` (`RfDocumentInfo`,
  `RfDocumentPolicy`, `RfDocumentFlags`, `RfDocumentSourceType`),
  `rfUnloadDocument`, `rfGetDocument`.
- Signed asset bundles: `rfSetAssetBundleSigned`.
- New `RfStructureType` values 30 and 31.

## 0.2.4

Adds (callers of 0.2.0 to 0.2.3 keep working):

- Apps and windows: the handles `RfApp` and `RfWindow`; `rfCreateApp`
  (`RfAppCreateInfo`, `RfRendererPreference`, `RfAppFlags`), `rfDestroyApp`,
  `rfCreateWindow` (`RfWindowCreateInfo`), `rfDestroyWindow`,
  `rfGetWindowState` (`RfWindowState`), `rfSetWindowTitle`,
  `rfSetWindowSize`, `rfSetWindowMinSize`, `rfSetWindowPosition`,
  `rfSetWindowVisible`, `rfFocusWindow`, `rfSetWindowFullscreen`.
- The run loop: `rfRun` (`RfFrameFn`), `rfPollEvents`, `rfRenderWindow`,
  `rfWakeApp`, `rfQuit`; app and window events with `rfNextAppEvent`
  (`RfAppEvent`, `RfAppEventType`).
- Services: `rfSetClipboardText`, `rfRequestClipboardText`,
  `rfShowFileDialog` (`RfFileDialogInfo`, `RfFileDialogType`), `rfOpenUrl`.
- Widgets: `rfEnableWidgets`.
- New `RfStructureType` values 25 to 29.

## 0.2.3

Adds only (callers of 0.2.0 to 0.2.2 keep working):

- Modes: the enum `RfMode` (release, debug, editor), `rfGetMode`,
  `rfSetMode`, and `rfWidgetGetMode` for native widgets.
- The node properties `debug-only` and `editor-only` (property tables, not
  the ABI).

## 0.2.2

Adds only (callers of 0.2.0 and 0.2.1 keep working):

- Markup components: `rfLoadComponents`, `rfLoadComponentsFile`,
  `rfEnumerateComponents`.
- The `slot` and `part` properties of every node (property tables, not
  the ABI).

## 0.2.1

Adds (callers of 0.2.0 keep working):

- Language servers for code editors (`rf-lsp`): `rfLanguageServerConfigure`,
  `rfLanguageServerSetWakeCallback` (`RfWakeFn`),
  `rfCodeEditorStartLanguageServer`, `rfCodeEditorStopLanguageServer`,
  `rfCodeEditorGetLanguageServerStatus`.
- `RF_CODE_EVENT_COMPLETION_ACCEPTED` (14): an item of the completion list
  went in.

## 0.2.0

Breaks callers of 0.1:

- `sType`/`pNext` at the start of `RfInputEvent`, `RfAction`, `RfWidgetEvent`,
  `RfWidgetState`, `RfTextStyle`, `RfTextMetrics`, `RfTextLine`,
  `RfScrollToInfo`, `RfPropertyDesc` and `RfPropertyField`. Structs the app
  fills (`RfInputEvent`, `RfTextStyle`, `RfScrollToInfo`, `RfPropertyDesc`,
  `RfPropertyField`) must have `sType` set, else the call returns
  `RF_ERROR_INVALID_ARGUMENT`.
- `sType`/`pNext` also at the start of the code editor's `RfCodeDiagnostic`,
  `RfCodeMarker` (the app fills them: `sType` must be set) and `RfCodeEvent`.
- `RfInputEvent` gains `pointerKind`, `pointerId`, `pressure`, `tiltX`,
  `tiltY` and `timestampNs` (kept for touch, pen and latency work; not used yet).
- `RfTypeCreateInfo` gains `pEvents`/`eventCount`; `RfTypeInfo` gains `eventCount`.
- New `RfStructureType` values 7 to 24.

Adds:

- Tree reads: `rfGetRoot`, `rfGetParent`, `rfGetFirstChild`, `rfGetLastChild`,
  `rfGetNextSibling`, `rfGetPreviousSibling`, `rfGetChildCount`,
  `rfGetChildren`, `rfGetNodeType`, `rfGetNodeById`, `rfQuerySelector`,
  `rfQuerySelectorAll`, `rfHitTest`, `rfGetNodeBox` (`RfNodeBox`),
  `rfGetComputedValue`, `rfGetText`, `rfGetTextContent`.
- Events in reflection: `rfGetEventInfo` (`RfEventInfo`), `RfEventDesc` for
  `rfRegisterType`.
- Node life-cycle: `rfSetNodesDestroyedCallback` (`RfNodesDestroyedFn`,
  `RfDestroyedNode`), `rfSetNodeUserData`, `rfGetNodeUserData`.
- Batches: `rfApplyCommands` (`RfCommand`, `RfCommandType`).
- Loaders: `rfGetProcAddress` (`RfVoidFunction`), `rfEnumerateExtensions`
  (`RfExtensionProperties`), the `RfPointerKind` enum, `RF_MAKE_VERSION`,
  `RF_EXTENSION_ENUM_BASE`.
