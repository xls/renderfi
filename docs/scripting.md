# Scripting plan

Status: **AngelScript is done** as a generated binding plus an example host
(see [guide/scripting.md](guide/scripting.md)). **JavaScript and TypeScript
on QuickJS are done** the same way (`bindings/quickjs`, `examples/quickjs`,
[guide/typescript.md](guide/typescript.md)). **Script sections in markup
and the script host registry are done** (`<script type="...">`,
`rfRegisterScriptHost`): they are made for any language. A small third
language is still a plan.

The user wants to try a few script languages before choosing: AngelScript
first, one more small embeddable language, and QuickJS (JavaScript /
TypeScript) last. Lua was rejected. The point of the first ones is to show
that scripting is **an extension**: a script host is a separate crate built
on the public API and on bindings generated from `spec/renderfi.rfspec`,
with no change to the engine.

## What the API must keep true (checklist)

These hold today; keep them true when adding features.

1. **One spec, generated bindings.** Every C function, struct, enum, flag,
   callback type and the node type and property tables come from the spec.
   A new language binding is a new emitter in `crates/rf-gen`; no
   hand-written glue per function.
2. **Runtime reflection.** Types, properties (kind, default, flags, docs,
   enum keywords), events (handler property, payload kind) and atoms are
   queryable at run time (`rfEnumerateTypes`, `rfGetTypeInfo`,
   `rfGetPropertyInfo`, `rfGetEventInfo`), and so is the live tree (the tree
   reads: `rfGetChildren`, `rfQuerySelectorAll`, `rfGetComputedValue`...). A script host can expose every
   node type and property without code generation if it wants.
3. **Plain data across the boundary.** Values are a tagged struct
   (`RfValue`), strings are pointer + length, no unions, no varargs, no
   structs by value. Every language can bind this.
4. **Handles, not pointers.** Nodes are generational `u64` handles; a stale
   handle gives an error, never a crash. Scripts may keep handles freely.
5. **Callbacks with user data.** Native widgets, custom renderers, loaders
   and the destroy callback take function pointers plus `void* userData`, so
   a host can route them to script closures. Every node has one user data
   slot (`rfSetNodeUserData`), cleared when the node is destroyed and given
   to the destroy callback, so a garbage-collected host can drop its
   wrappers.
6. **Actions, not calls into script.** The UI reports what happened as
   actions (`rfNextAction`); the host decides which script function runs.
   The engine never calls script code during layout or paint except through
   native widget callbacks the host registered; the destroy callback runs
   after the frame, at the end of `rfUpdate`. Inside any callback, owner
   functions return `RF_ERROR_BUSY` and `any` changes are queued.
7. **Threading rules in the spec.** Every function is marked `free`, `any`
   or `owner`; a host can run scripts on the owner thread or post work from
   worker threads through transactions.
8. **Errors as results.** Every call returns `RfResult` with
   `rfGetLastError` for the message; hosts map that to exceptions.
9. **Registration from any language.** `rfRegisterType` (with the native
   widget callback table) lets scripts define new widgets usable in markup.
10. **Components from any language.** `rfLoadComponents` defines markup
   components (a template, typed props, slots, scoped style, actions);
   `rfEnumerateComponents` lists them and their props are plain
   properties. A script gives a component code by deriving it from a type
   it registered with `rfRegisterType` (`<component scoped base="my-widget">`),
   or by reacting to its actions. No script component model is needed:
   every host shares the same components (docs/guide/components.md).

11. **Scripts of documents that are not trusted get their rights from
   the document's policy.** Markup loaded with `Ui::load_document` (C:
   `rfLoadDocument`) lives in a sandbox (docs/security.md). A script host
   must keep that sandbox whole:
   - Before it runs anything for a node, it asks which document the node
     is in (`Ui::document_of`, C: `rfGetDocument`). Nodes of the app are
     in none: their scripts are the app's own and trusted.
   - A script of a document may use only the capabilities in that
     document's policy (`DocumentPolicy::capabilities`,
     `Ui::document_capabilities(node)`). The list is empty by default, and
     an empty list means the host runs **no script at all** for the
     document. The host defines the names (for example `timers`,
     `storage:feed`, `fetch`); renderfi only stores them.
   - No capability may give a script more than the policy gives the
     markup. A script's tree access stays inside its container; files it
     asks for go through the asset loader, so the origin policy and the
     limits hold; actions it sends go through the same list as `on-*`
     actions; it cannot register types (`rfRegisterType`), define
     components or load other documents.
   - A host does not look for script code in markup by itself. renderfi
     keeps the `<script>` sections and gives a host only the ones it may
     run. For a document that is not trusted that is none, unless the
     policy lists the script type (`DocumentPolicy::scripts`). Then the
     host gets the section with its document (`ScriptSection::document`),
     and the rules above hold for it.

13. **Script sections belong to the engine, script code to the host.**
   Markup can hold `<script type="text/x">` in a document and in a
   component. The engine keeps each section (type, text, place in its
   file, document or component) and calls the host that is registered for
   the type: load, unload, reload with a new text, and call a function by
   the name of an action. The host interface names no language. A new
   language is a new host and a new MIME type, with no change in the
   engine (guide/scripting.md, "Writing a host for a new language").

12. **Plugins of the app (an editor's script plugins) are owners.** A host
   makes one owner per plugin (`rfCreateOwner`) and makes it current
   around each call into the plugin (`rfSetCurrentOwner`). What the plugin
   registers then goes away with `rfDestroyOwner`; hot reload is
   `rfBeginOwnerReload` / `rfEndOwnerReload`. A script exception in a
   widget callback becomes `rfWidgetFail`, other script errors
   `rfReportDiagnostic`; `rfSetOwnerBudget` reports slow callbacks. The
   host stops runaway scripts itself (the VM's interrupt hook). Capability
   lists per owner are the host's job, at its binding layer (see
   docs/reviews/2026-11-28-c-api-audit.md, which also plans the
   AngelScript emitter).

## Plan for the first hosts

Each host is a crate `crates/rf-script-<lang>` plus a generated binding
module, and a demo that rebuilds one modeler panel from script.

1. **AngelScript** (C++, statically typed, very close to C++/C# syntax,
   small, good for game-engine style tools). Bind through its
   `RegisterObjectType`/`RegisterGlobalFunction` API, generated by a new
   rf-gen emitter from the spec.
2. **One more small language**, candidates (all embeddable C, MIT-like
   licences): Wren (classes, fibers, tiny), Squirrel (game scripting,
   C-like), or a WebAssembly interpreter (wasm3) so any language that
   compiles to WASM can script the UI. Decide with the user.
3. **QuickJS** (JavaScript; TypeScript by type stripping in the host's
   compile stage): done as `examples/quickjs`. It came before the second
   small language, because agents that port React apps need it.

Each host must show: generated bindings (no hand glue per function),
script-defined widgets via `rfRegisterType`, action handling, hot reload of
script files through the asset system, and errors with file and line.

## Open questions for later

- Sandboxing: the capability list per document exists (checklist item
  11); each host has to map its API to capability names and enforce them.
- Debugging: breakpoints and a script console in the devtools.
- Performance budget: script work per frame shown on its own profiler lane.
