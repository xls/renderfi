---
name: add-script-language
description: Add a script language to renderfi with a generated binding and a host outside the core, on the model of the AngelScript host. Use when you embed a script language (for plugins, app logic or widgets in script), work on examples/angelscript, or handle owners, hot reload and script errors.
---

# Add a script language

renderfi has no script language inside. A language is added from outside, in two parts:

1. **A binding emitter** in `crates/rf-gen`. It reads the spec and writes the glue for the language. Nothing is written per function. This part is the skill `add-language-binding`.
2. **A host.** A program or a library that embeds the language, compiles the generated glue and loads scripts. No core crate depends on it.

There are two hosts made this way. AngelScript (a static language): the emitter `crates/rf-gen/src/emit_angelscript.rs`, the glue in `bindings/angelscript`, the host `examples/angelscript/host.cpp` and the scripts in `examples/angelscript/scripts`. JavaScript and TypeScript on QuickJS (a dynamic language): the emitter `crates/rf-gen/src/emit_quickjs.rs`, the glue and `renderfi.d.ts` in `bindings/quickjs`, the host `examples/quickjs/host.cpp` with its type stripper `tsparse.cpp` and its completion `completion.cpp`. Read [scripting.md](../../../docs/guide/scripting.md), [typescript.md](../../../docs/guide/typescript.md) and the plan `docs/scripting.md` first.

## What is on master, and what is coming

| part | state |
|---|---|
| generated bindings for a script language (AngelScript) | on master |
| the example host with plugins, hot reload, diagnostics and a time limit | on master |
| owners, reload and diagnostics in the C API (`rfCreateOwner`, `rfBeginOwnerReload`, `rfReportDiagnostic`, `rfWidgetFail`, `rfSetOwnerBudget`) | on master |
| native widgets written in script | on master |
| a script host registry in the library: a host registers itself for MIME types (`rfRegisterScriptHost` with load, unload, reload and call; `Ui::register_script_host` in Rust) | on master |
| script sections in markup (`<script type="text/angelscript">`, inline or `src=`), each under its own owner, reload from text or file, diagnostics mapped to `.rfml` lines; the live demo (`--live`, `examples/angelscript/live/counter.rfml` and its TypeScript twin `examples/quickjs/live/counter.rfml`; both hosts share `examples/scripting/live_editor.h`) | on master |
| native plugins in the host (`rf_as_host --plugins DIR`): their functions bound from the registry (`rfEnumerateFunctions`) with one generic trampoline, kept over a hot reload of the plugin (the skill `write-a-plugin`) | on master |
| editor help from the host: completion, hover and signature help in the code editor (`rfCodeEditorAttachScript`) and in VS Code (`rfRunLanguageServer`); help to write native widgets; the checklist of native widgets on script widgets (`rfCheckNativeWidgets`) | on master |
| compile stages: `compile` apart from `load`, a cache of artifacts (memory, a folder, the assets), builds ahead of time (`rfCompileScripts`, `rf-bundle pack --compile-scripts`), `<script defer>` and `<script async>` | on master |
| QuickJS: JavaScript and TypeScript, with declarations for editors, type stripping, ES modules, Promises and fetch | on master (`examples/quickjs`) |
| a second small language | planned (`docs/ROADMAP.md`, part 5) |

A new host registers for its MIME type and gets the sections of that type; see [scripting.md](../../../docs/guide/scripting.md) for the host interface and the section rules. Sandboxed documents run no script unless their policy lists the type.

## Steps for a new host

1. **Write the emitter** (the skill `add-language-binding`) and generate the glue.
2. **Embed the language** and register the generated API. Give scripts the context (`Context@ ui` in the example) and a way to print.
3. **One owner per plugin.** `rfCreateOwner`, then run the script's `load()` with the owner current (`rfSetCurrentOwner`). What the plugin registers then belongs to the owner: nodes, types, components, stylesheets, images, render targets, meshes, timers.
4. **Give actions to the scripts.** The host reads `rfNextAction` and calls the script's handler (`onAction` in the example). The engine never calls script code in the middle of a frame, except through native widget callbacks that the host registered.
5. **Map errors.** A negative `RfResult` becomes the language's exception with the text of `rfGetLastError`. A script error or a compile error becomes a diagnostic with the file and the line (`rfReportDiagnostic`). A script error inside a widget callback calls `rfWidgetFail`: that widget stops, the host goes on.
6. **Limit the time** of a script call (the example aborts after 2 seconds), and set `rfSetOwnerBudget` for widget callbacks.
7. **Unload** with the script's `unload()` and then `rfDestroyOwner`: everything the plugin made goes.
8. **Hot reload**: see below.
9. **Write a headless test** like the example's `--test` mode, and run it from a Rust test (`crates/rf-gen/tests/angelscript_host.rs`).
10. **Editor help and a compile stage**: see [Completion](#completion) and [Compile stages](#compile-stages) below.

## Completion

A host answers what an editor asks about its code. The code editor asks
for a script section or a script file (`rfCodeEditorAttachScript`, Rust:
`Assist::attach_script`). VS Code and other editors ask through the
language server (`rfRunLanguageServer`, Rust: `rf_lsp::serve::run`). The
answers come from the host, so they fit the code that runs. Read
[editor help](../../../docs/guide/scripting.md#editor-help-completion-hover-and-signature-help).

What a host must answer:

| callback | question | answer with `rfAnswerScriptQuery` |
|---|---|---|
| `complete` | what fits at the place (a word starts, `.`, `::`, Ctrl+Space) | one `RF_SCRIPT_ANSWER_ITEM` per item: label, kind, detail, insert, doc, `caretBack`, and where the replaced text starts |
| `hover` | the doc of the thing at the place | one `RF_SCRIPT_ANSWER_HOVER`: its range and the doc |
| `signature` | the call around the place | one `RF_SCRIPT_ANSWER_SIGNATURE`: the declaration, the ranges of its parameters, the active one |

Also set `extensions` (`"as"`): a file with one of them goes to the host,
with its path.

How the AngelScript host does it (`examples/angelscript/completion.cpp`):

1. **The live engine.** It reads the types, methods, properties, global
   functions, enums and funcdefs from AngelScript's reflection. That
   includes the functions of plugins that were loaded while the app runs.
2. **The module** that was built from the code last.
3. **A light scanner of the text** as the editor has it now. It finds the
   classes, the functions, the globals, and the parameters and locals of
   the function at the place. It follows chains (`a.b().c`), `this` and
   `Enum::`.
4. **Docs from the spec.** The generated binding has them
   (`rfas::doc("Context::setProperty")`), and the host adds its own names.
5. **Native widgets.** In a class that implements `NativeWidget` the
   missing callbacks complete as skeletons (`rfas::widgetMethods`), with
   "Implement missing members" and a "New native widget" template. The
   docs of the callbacks say what the engine does already. The host runs
   the checklist (`rfCheckNativeWidgets`) on the widget classes. It shows
   each problem as a warning at the line of the callback.

## Compile stages

A language that compiles builds a text apart from starting it. Read
[compile stages, defer and async](../../../docs/guide/scripting.md#compile-stages-defer-and-async).

| field of `RfScriptHostInfo` | what it does |
|---|---|
| `compile` (`thread=any`) | `RF_SCRIPT_COMPILE_SOURCE`: build the text into an artifact (`pArtifact->artifact`) and give its bytes for the cache (`pData`). `RF_SCRIPT_COMPILE_CACHED`: make the artifact from bytes it gave before. Problems go in `pDiagnostics` |
| `free` | drop an artifact that is not started |
| `version` | the version of the compiler and the API, a part of the cache key |
| `load`, `reload` | start the artifact in `RfScriptInfo.artifact` |

How the AngelScript host does it: `compile` builds a module, and its
bytecode is the artifact. One build runs at a time. A build runs no script
code: `asEP_INIT_GLOBAL_VARS_AFTER_BUILD` is off, and `load` makes the
globals. So a build on a worker thread (`<script defer>`, `<script async>`)
touches nothing that runs. `rf_as_host --compile-scripts` builds the
sections of an asset folder for `rf-bundle pack --compile-scripts`.

## A checklist for a C#, Lua or JavaScript host

- [ ] A binding emitter in `crates/rf-gen` (the skill `add-language-binding`), and the docs of the spec in it, for completion.
- [ ] `rfRegisterScriptHost` for the MIME types (`text/lua`, `text/javascript`, `module`), before any markup loads.
- [ ] `load`, `unload`, `reload`, `call`: one module or environment per section, the owner current, errors as diagnostics with the line.
- [ ] A time limit for script calls (a line hook or an instruction hook).
- [ ] `extensions`, `complete`, `hover`, `signature`: answers from the live engine and a scanner of the text, with the docs of the spec.
- [ ] In a widget class: the missing callbacks as skeletons, "Implement missing members", a "New native widget" template that keeps the checklist.
- [ ] The checklist on script widgets (`rfCheckNativeWidgets`): its setup runs the registration again in the new context. Warnings at the lines.
- [ ] If the language compiles (C# to IL, TypeScript to JavaScript, Lua to bytecode): `compile`, `free`, `version`, and bytes that `RF_SCRIPT_COMPILE_CACHED` loads again. A build must not run script code.
- [ ] `--language-server` (`rfRunLanguageServer`) and `--compile-scripts` (`rfCompileScripts`) in the host program.
- [ ] `--live FILE.rfml`: include `examples/scripting/live_editor.h` (C API only), give it the actions `live.edit` and `live.apply` (`live.handle(name)`), call `live.sync()` once per frame, and open it with the editor syntax of the language. A live counter twin in `live/counter.rfml`.
- [ ] A headless test like `rf_as_host --test`, run from a Rust test.
- [ ] For a dynamic language: declarations of the API for editors (like `renderfi.d.ts`), checked by the language's own checker.
- [ ] A benchmark next to `rf_qjs_host --bench`, `rf_as_host --bench` and `cargo run --release -p renderfi --example script_cost`.

## Lessons of the QuickJS host

What a second, dynamic language taught, for the next host:

- **Share the rules, not the code per function.** The QuickJS emitter
  takes `SKIP` and `ruled_out` from the AngelScript emitter, so both
  bindings leave out the same functions for the same reasons.
- **A dynamic language needs declarations for its editor.** QuickJS keeps no
  types, so the emitter also writes a declaration file (`renderfi.d.ts`)
  with the docs of the spec. The host's completion reads it with the same
  parser that strips the types, and it type-checks with `tsc` (try it when
  you change the emitter).
- **Plain values beat wrapper types.** Enums as strings (`"harbor"`), structs
  as plain objects, `RfValue` as a plain value, several outs as an object:
  a script reads like web code, and the glue checks every value.
- **Keep lines, and you need no source map.** A transform that writes
  spaces where it erases keeps every line and column. Refuse what needs
  code of its own, with its line, instead of writing that code.
- **Build in a runtime of its own.** A compile on a worker thread must not
  touch the runtime that runs scripts: a QuickJS build makes a runtime for
  itself, and gives empty modules for the imports (it loads them while it
  compiles). Bytecode moves between runtimes.
- **Run jobs only where the host is in charge.** Promise reactions must not
  run inside a callback of the library (rfUpdate, painting): the host runs
  them after its own calls into script and once per frame.
- **State over a reload needs names.** A module hides its variables, so the
  host appends two functions that read and write the top-level names; the
  stripper's parse gives the names.
- **Web APIs on the bindings.** `fetch` and `AbortController` are a page of
  JavaScript on `ui.net.fetch` and the cancel groups, not C code.

## Hot reload

1. Compile the file into a new module. When it does not build, report the errors as diagnostics and keep the old code running.
2. Copy the old module's globals into the new one, by name and type.
3. `rfBeginOwnerReload`, the new `load()` with the owner current, `rfEndOwnerReload`. What `load()` registers again under the same name stays in place. The rest is removed.
4. Drop the old module.

So `load()` must find its nodes first (`getNodeById`) and make them only when they are missing. Then panels stay where the user docked them, and state stays.

## Build and test the example host

```sh
scripts/build_angelscript_example.sh             # the C library, AngelScript, the host, then the headless test
scripts/build_angelscript_example.sh --no-test   # only build out/angelscript/rf_as_host
out/angelscript/rf_as_host --language-server     # completion for an editor, on stdin and stdout
```

The QuickJS host is built and tested the same way:

```sh
scripts/build_quickjs_example.sh                 # the C library, QuickJS, the host; then the headless test
scripts/build_quickjs_example.sh --bench         # what a handler and a loop of JavaScript cost
```

The script gets AngelScript with `scripts/bootstrap_angelscript.sh` (pinned in `third_party/angelscript.lock`, never in git). The test opens no window. Do not run the host with `--window` as an agent.

## The example scripts

| script | what it shows |
|---|---|
| `examples/angelscript/scripts/hello.as` | markup, a button, a counter, `onAction`; a script error becomes a diagnostic |
| `examples/angelscript/scripts/widget.as` | a native widget class with `measure`, `paint`, `event` and `access` |
| `examples/angelscript/scripts/plugin.as` | an editor plugin: a dock panel, a menu item, a property grid; unloading removes all of it |
| `examples/angelscript/scripts/modeler.as` | a dock with an outliner, a 3D viewport and a property panel |

## Rules

- The host is an example or a crate of its own. The core, `rf-capi` and the widgets never depend on a script language.
- No glue by hand per function. When a function cannot be bound, fix the spec's marks or put it on the skip list with the reason.
- Handles lent to a callback (`own=callback`: the painter, the widget) must be checked on every use, so a script that keeps one gets an exception and not a crash.
- Scripts run on the owner thread only. Leave out callbacks that come from other threads (`thread=any`, `thread=worker`).
- The host owns the context, the app and the windows. Scripts must not create or destroy them.
- Script state that must live over a reload is plain data in globals, or is saved in `unload()`.
- Documents that are not trusted get their rights from a policy: read `docs/security.md` before a host runs scripts of remote documents.
