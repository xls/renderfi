---
name: add-script-language
description: Add a script language to renderfi with a generated binding and a host outside the core, on the model of the AngelScript host. Use when you embed a script language (for plugins, app logic or widgets in script), work on examples/angelscript, or handle owners, hot reload and script errors.
---

# Add a script language

renderfi has no script language inside. A language is added from outside, in two parts:

1. **A binding emitter** in `crates/rf-gen`. It reads the spec and writes the glue for the language. Nothing is written per function. This part is the skill `add-language-binding`.
2. **A host.** A program or a library that embeds the language, compiles the generated glue and loads scripts. No core crate depends on it.

The model is AngelScript: the emitter `crates/rf-gen/src/emit_angelscript.rs`, the glue in `bindings/angelscript`, the host `examples/angelscript/host.cpp` and the scripts in `examples/angelscript/scripts`. Read [scripting.md](../../../docs/guide/scripting.md) and the plan `docs/scripting.md` first.

## What is on master, and what is coming

| part | state |
|---|---|
| generated bindings for a script language (AngelScript) | on master |
| the example host with plugins, hot reload, diagnostics and a time limit | on master |
| owners, reload and diagnostics in the C API (`rfCreateOwner`, `rfBeginOwnerReload`, `rfReportDiagnostic`, `rfWidgetFail`, `rfSetOwnerBudget`) | on master |
| native widgets written in script | on master |
| a script host registry in the library: a host registers itself for MIME types (`rfRegisterScriptHost` with load, unload, reload and call; `Ui::register_script_host` in Rust) | on master |
| script sections in markup (`<script type="text/angelscript">`, inline or `src=`), each under its own owner, reload from text or file, diagnostics mapped to `.rfml` lines; the live demo `examples/angelscript/live/counter.rfml` | on master |
| native plugins in the host (`rf_as_host --plugins DIR`): their functions bound from the registry (`rfEnumerateFunctions`) with one generic trampoline, kept over a hot reload of the plugin (the skill `write-a-plugin`) | on master |
| a Lua host, then QuickJS: to show that scripting does not depend on one language | planned (`docs/ROADMAP.md`, part 5) |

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
