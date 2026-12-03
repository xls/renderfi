# Scripting: script sections, script hosts, generated bindings, plugins and hot reload

renderfi has no script language inside. The core and the C library
(`rf-capi`) only offer what any binding needs: a C API described by one
spec (`spec/renderfi.rfspec`), script sections in markup with a registry
of script hosts, owners for plugins, hot reload, diagnostics and time
budgets. A script language is added from outside, in two parts:

1. **A binding emitter in `crates/rf-gen`.** It reads the spec and writes
   the glue for one language. Nothing in it is written per function, so a
   new function in the spec reaches the scripts after `cargo run -p rf-gen`.
2. **A host.** A program (or a library of yours) that embeds the language,
   compiles the generated glue and loads scripts. It registers itself for
   the `<script>` sections of its language
   ([the script host registry](#the-script-host-registry)). The example
   host is in `examples/angelscript`. No core crate depends on it.

AngelScript is the first language done this way. JavaScript and
TypeScript on QuickJS are the second: the example host in `examples/quickjs`,
with the binding `bindings/quickjs` and a TypeScript declaration file of the
API. See [the QuickJS host](#the-quickjs-host-javascript-and-typescript)
below and [typescript.md](typescript.md). The plan is in
[../scripting.md](../scripting.md).

## How the bindings are generated

`cargo run -p rf-gen` writes, among the other outputs:

| file | what it is |
|---|---|
| `bindings/angelscript/renderfi_as.h` | what a host calls: `rfas::registerApi(engine)`, `rfas::shutdown`, `rfas::describe`, `rfas::report`, `rfas::setErrorHook`, `rfas::copyGlobals`, `rfas::setArg` |
| `bindings/angelscript/renderfi_as.cpp` | the glue for every function, struct, enum, flag and callback type, and the registration |
| `bindings/angelscript/as.predefined` | the API as script declarations with their docs, for editors (the AngelScript language server angel-lsp reads a file of this name) |

`cargo run -p rf-gen -- --check` fails when one of them is stale, like for
every other output. The rules live at the top of
`crates/rf-gen/src/emit_angelscript.rs`. In short:

| C (spec) | AngelScript |
|---|---|
| `RfContext`, `RfWindow`, `RfApp` | reference types `Context@`, ... owned by the host |
| the groups of the spec (`group=`) | the objects of [c-and-bindings.md](c-and-bindings.md#objects): `Context@` has the methods of `ui`, a part is a property that gives a type of its own (`ui.styles.set(...)`, `ui.engine.plugins.reload(...)`), a group without a handle is a namespace (`trace::begin(id)`) |
| `RfWidget`, `RfPainter`, `RfTextLayout`, the handles marked `own=callback` | reference types that are valid only during the callback that gave them. The glue checks every use and throws a script exception for a stale one, so a script that keeps a `Painter@` cannot crash the host |
| `RfNode`, `RfOwner` (u64 handles) | value types `Node`, `Owner` with `uint64 id`, `==` and `isNull()`. `Node` has the methods of the group `node` (`node.set(...)`, `node.layout()`, `node.tree.addItem(...)`); they act on the context the host gave with `rfas::setContext(engine, &ui)` |
| `rfSetProperty(ctx, node, atom, &value)` | `node.set(atom, value)`, and `node.set("text", value)`: every `RfAtom` parameter of a method of the context, its parts or a node also takes a string |
| `const char* s` + `size_t sLength` | `const string &in s` |
| `out const char** p` + `out size_t* n` | a returned `string` (copied at once) |
| `const T* p len=n` + `n` | `const array<T>@ p`; `len=6` (a fixed count) is checked |
| two-call arrays (`inout uint32_t* pCount`, `out T* p len=pCount`) | a returned `array<T>@` |
| one out parameter | the return value; several: `&out` parameters |
| `empty` (may return `RF_EMPTY`) | returns `bool` (true: there was something), outs as `&out`; a single node or string out is returned (0 or "" when empty) |
| a `nullable` string field | an empty string is passed as NULL (none) |
| negative `RfResult` | a script exception with the text of `rfGetLastError` |
| structs | value types with the same fields; strings are `string`, pointer arrays `array<T>@`, fixed arrays indexed (`d.model[3]`); `sType`/`pNext` are set by the glue |
| an optional struct parameter | an overload without it |
| enums, flag bits | `enum` with the C value names (`RF_SUCCESS`); flags are `uint` typedefs with `const` values |
| callback parameters | funcdefs (`UndoFn@`): a script function or a delegate; only callbacks marked `thread=owner` (a script runs on the owner thread) |
| `RfNativeWidgetInfo` callbacks | methods of a script class (below) |

All glue uses AngelScript's generic calling convention, so it works on every
CPU AngelScript runs on, also built with `AS_MAX_PORTABILITY` (the build
script does that on CPUs other than x86-64).

### What is not bound, and why

Some functions are left out on purpose. Two rules on the spec's marks
(`ruled_out` in `emit_angelscript.rs`) leave out:

- the functions that make or free a dispatchable handle the caller owns
  (`destroy=`: `rfCreateContext`, `rfDestroyContext`, `rfCreateApp`,
  `rfDestroyApp`, `rfCreateWindow`, `rfDestroyWindow`): the host owns them;
  a script that destroyed one would leave handles dangling;
- the functions whose callback comes off the owner thread (`thread=any` or
  `thread=worker`: `rfSetTargetRenderer`, `rfLanguageServerSetWakeCallback`):
  a script runs only on the owner thread.

The others are listed in `SKIP` at the top of `emit_angelscript.rs` with the
reason: the loop (`rfRun`, `rfPollEvents`, `rfNextAppEvent`), which the host
runs, and `void*` and C function pointers (`rfSetNodeUserData`,
`rfGetNodeUserData`, `rfGetProcAddress`): scripts keep their own maps; and
the script host itself (`rfRegisterScriptHost`, `rfUnregisterScriptHost`): the
host is the script host. Scripts do get the functions around sections
(`ui.engine.scripts.enumerate()`, `ui.engine.scripts.getInfo`, `ui.engine.scripts.reload`,
`ui.engine.scripts.getDiagnostics`), so an editor for scripts can be a script. A test
(`every_function_is_bound_or_skipped`) fails when a spec function is neither
bound, nor left out by a rule, nor in `SKIP`. So a new function that the
rules cannot bind (a `void*` parameter, a pointer without `len=`) stops CI
until someone either fixes the spec or writes down why scripts do not get it.

Struct fields that cannot be bound (a `void*`, a pointer without `len=`) are
left out of the script type and stay zero; the generated `.cpp` names each.

### Functions of optional parts

A slim C library leaves parts out (its Cargo features, see
[slim-builds.md](slim-builds.md)): the widgets, the code editor, the
sandbox, the CPU renderer and more. In the spec each function of such a
part has a `feature=` tag that names the Cargo feature of rf-capi
(`fn rfEnableWidgets ... feature=widgets`), and a struct that only those
functions use has one too. rf-gen checks the tags: the name must be a
feature in `crates/rf-capi/Cargo.toml`, it must have a bit in
`RfFeatureFlags` (the bit whose doc says "feature <name>"), and a function
without the tag must not use a struct with one.

`rfas::registerApi(engine)` registers a function of a part only when
`rfGetFeatures` says the library has that part. A script that calls a
function of a part that is left out then does not compile, and the
compiler names the function. A tool that checks scripts for every build
of the library registers everything with
`rfas::registerApi(engine, rfas::Features::All)`. Then a call of a function whose part is left out throws a script exception
(`RF_ERROR_FEATURE_NOT_PRESENT`). Types (structs, enums, flags) are always
registered. `as.predefined` declares every function, for editors.

### Errors

Errors are script exceptions, not return codes: a call that fails stops the
script function at that line, and the host turns the exception into a
diagnostic with the file and the line. Scripts that expect a failure can
catch it (`try { ... } catch { ... }`). Positive codes (`RF_QUEUED`,
`RF_EMPTY`, `RF_INCOMPLETE`) are not errors.

## The shared model

All emitters read one model of the spec, `crates/rf-gen/src/model.rs`, so
none of them decides again what a declaration means:

- `PRIMS` is the only table of C primitives, with the name of each one in
  Rust, Python ctypes, Swift and AngelScript and its size (the ABI manifest
  uses the sizes).
- `Model::ty(name)` says what a type name is: a primitive, `RfBool32`, a
  typedef, an enum, flags, a handle (with its `own=` and `destroy=`), a
  struct or a callback (with its `thread=` and `reenter=`).
- `Model::args(f)` gives every parameter of a function its shape: a string
  and its length (`StrIn`), an array and its count (`ArrayIn`), a struct
  (`StructIn`), a value, a callback and its user data (`Callback`), a free
  callback, a string or bytes given back (`StrOut`, `BytesOut`), one value
  given back (`ValueOut`), the two-call idiom (`TwoCall`), or an out array
  the caller sizes (`ArrayOut`). The lengths, counts and user data are
  `Partner { of }`: the glue fills them. The parameter keeps its marks
  (`optional`, `nullable`, `life=`, `destroy=`).
- `Model::fields(s)` does the same for struct fields: `sType`/`pNext`, a
  string and its length, a NUL terminated string, an array and its count, a
  fixed array, a nested struct, a value, a callback.
- `destroy_of`, `receiver`, `async_fns`, `string_fields` and `life_text`
  answer the questions every binding asks.

The spec checks these shapes and marks (`crates/rf-gen/src/marks.rs`), so an
emitter can trust them. `crates/rf-gen/src/snapshots.rs` shows what each
emitter writes for a small spec that uses every mark.

## Adding another language

A language emitter is one more file in `crates/rf-gen/src`:

1. Write `emit_<language>.rs` with a `generate(spec)` that returns the
   files. Make a `Model::new(spec)`, map `Ty` to the language's types (add
   a column to `PRIMS` for its primitive names), and walk `Model::args(f)`:
   decide for each shape what the language makes of it, and skip the
   `Partner`s. Use the marks for what they say: free owned results
   (`destroy=`) with the language's own tool (a destructor, `deinit`, a
   context manager, a finalizer), give `empty` results as an optional,
   bind `async=` functions as awaitables where the language has them, and
   keep callbacks off the owner thread (`thread=any|worker`) out of code
   that must run on it. Reuse `emit_cpp::member_name` and `common_prefix`
   for method names.
2. Keep a skip list with reasons and a coverage test like
   `every_function_is_bound_or_skipped`.
3. Add the files to `outputs()` in `main.rs`, so `--check` covers them, and
   add the language to `snapshots.rs`.
4. Write the host outside the core: an example or a crate of its own. It
   registers for the script sections of its language (below), creates an
   owner per plugin file, sets it current around each call into the
   plugin, catches script errors in its callback trampolines and calls
   `rfWidgetFail` or `rfReportDiagnostic`.

## Script sections in markup

Markup can hold script code, in a document and in a component:

```html
<box>
  <component name="counter" scoped props="count:int=0">
    <script type="text/angelscript">
      void inc(Node self) {
          int n = int(self.get("count").integer);
          self.set("count", Value(int64(n + 1)));
      }
    </script>
    <text>{count}</text>
    <button on-click="inc"><text>Add</text></button>
  </component>
  <counter count="2"/>
</box>
```

renderfi still runs no code. It keeps each `<script>` as a **script
section**: its type, its text, the place of the text in its file, and its
document or component. It gives the section to the **script host** that
the app registered for the section's MIME type. The host embeds the
language. The rules:

- **`type` is required.** It is the MIME type of the language, like
  `text/angelscript`. A `<script>` whose type has no host is a load error.
  The error names the type and says how to register a host. Nothing of
  that markup is built. In a page of the HTML preset it is a warning
  instead, and the page loads without the script, as in a browser.
- **`src="ui/file.as"`** takes the text from an asset file. The path is
  from the asset root, like every path in markup. The element then has
  no text of its own. A changed file is reloaded while
  the app runs.
- **A script of a document** belongs to the root of its markup. If that
  root is destroyed, the script is unloaded.
- **A script inside `<component>`** belongs to the component. There is
  one script for all instances. The state of one instance is the
  script's business. Every call gets the instance node. The props of the
  instance are the place for its state (`ui.get`, `ui.set`,
  `rfGetProperty`, `rfSetProperty`).
- **Load order.** A section is loaded before the nodes of its document
  or the template of its component are built. So a script can register
  the widget types that its markup uses.
- **`ready`.** After the tree of a document is built, each of its scripts
  gets a call of the function `ready`. The action of that call has the
  root as its node. The script finds its nodes below the root
  (`ui.querySelector(root, "#label")`).
- **Actions call functions.** An action of a node inside a component (or
  a document) with scripts goes to those scripts first: `on-click="inc"`
  calls the function `inc`. The innermost component is asked first, then
  the components around it, then the document. If no script has a
  function of that name, the app gets the action as always.
- **Not in included files.** A `<script>` in a file that `<include>`
  loads is not loaded, and a warning says so. Put it in the document, or
  in a component.
- **The HTML preset** treats a `<script>` without a type as JavaScript
  (`text/javascript`). Without a host for JavaScript the page does not
  load, and the error says what to do. See
  [porting from the web](porting-from-the-web.md#script-sections-and-javascript).

- **`defer` and `async`** have the meaning of the web. A host with a
  compile stage builds such a section in the background, and the markup
  shows meanwhile. See [compile stages, defer and async](#compile-stages-defer-and-async).

A page without script sections pays nothing for any of this: every hook
starts with a check of an empty list.

### Reload

- **From text.** `ui.reload_script(id, text)` (C: `rfReloadScript`) gives a
  section a new text and reloads it now. A code editor calls it after the
  user stops typing. The markup file is not changed.
- **From files.** A markup file from an asset folder is built again after
  it changes. Its script sections are matched by their order. A section
  with the same text keeps running and is not touched. A section with
  another text is reloaded. A new one is loaded, and one that is gone is
  unloaded. The scripts of a document then get `ready` again, with the
  new root. A changed `src` file reloads only its section.
- **Errors keep the old code.** The host refuses a text that does not
  build. The section then keeps running the old code, and its
  diagnostics say why.

### Diagnostics

A host reports problems with positions in the section's text (line and
column from 1). renderfi adds the place in the file: line 3 of a script
that starts on line 10 of `card.rfml` is reported as `card.rfml:12`.

| | Rust | C |
|---|---|---|
| report | return them from `load` / `reload`, or `ui.report_script_diagnostic(id, d)` | `rfReportScriptDiagnostic` (allowed inside callbacks) |
| read, per section | `ui.script_diagnostics(id)` | `rfGetScriptDiagnostics` |
| read, all | `ui.take_warnings()` (`file:line:col: message`) | `rfNextDiagnostic` (the message starts with `[owner] file:line:col:`) |
| position in the file | `section.locate(line, col)` | `RfScriptInfo.line`, `.column` |

The list of a section starts again at each load or reload. An editor
that shows the text can put the list into its gutter as it is.

## The script host registry

A host is registered for the MIME types it takes. One host can take
several types. A type has one host.

**C** (`rfRegisterScriptHost`, one function and one info struct). The
callbacks are `load`, `unload`, `reload` and `call`. This is the
registration of the AngelScript host:

```cpp
// from: examples/angelscript/host.cpp#register-script-host
        // the script host of markup: <script type="text/angelscript"> sections
        RfScriptHostInfo hi{};
        hi.sType = RF_STRUCTURE_TYPE_SCRIPT_HOST_INFO;
        hi.types = kScriptType; // "text/angelscript"; several types are separated by spaces
        hi.typesLength = sizeof kScriptType - 1;
        hi.userData = this;
        hi.load = sectionLoad;     // build and start a section
        hi.unload = sectionUnload; // stop it and free its module
        hi.reload = sectionReload; // a new text: keep the state, or keep the old code
        hi.call = sectionCall;     // an action: call the script function of its name
        hi.extensions = "as";      // .as files: editors and the language server ask this host
        hi.extensionsLength = 2;
        hi.complete = assistComplete;   // a completion list (completion.cpp)
        hi.hover = assistHover;         // the doc of the thing at a place
        hi.signature = assistSignature; // the signature of the call around a place
        hi.compile = sectionCompile; // text -> a built module (any thread), or bytecode -> a module
        hi.free = artifactFree;      // a module that was never started
        hi.version = version_.data(); // the engine and the API: a part of the cache key
        hi.versionLength = version_.size();
        if (rfRegisterScriptHost(ui, &hi) < 0) return false;
```

The four callbacks of the AngelScript host:

```cpp
// from: examples/angelscript/host.cpp#script-host-callbacks
    static RfResult RF_CALL sectionLoad(void* user, const RfScriptInfo* info) {
        Host* h = static_cast<Host*>(user);
        h->discardPending();
        Section s;
        s.module = h->buildSection(*info, s);
        // (when it does not build, the messages are reported, and renderfi
        // keeps the section: a reload with a text that builds loads it)
        if (!s.module) return RF_ERROR_PARSE;
        h->sections[s.id] = s;
        h->callSection(h->sections[s.id], "void load()");
        return RF_SUCCESS;
    }

    static void RF_CALL sectionUnload(void* user, const RfScriptInfo* info) {
        Host* h = static_cast<Host*>(user);
        Section* s = h->section(info->script);
        if (!s) return;
        h->callSection(*s, "void unload()");
        s->module->Discard();
        h->sections.erase(info->script);
    }

    // A new text for a running section: build it; when it builds, the new
    // module gets the old one's globals and runs load() again. renderfi
    // calls this between rfBeginOwnerReload and rfEndOwnerReload, so what
    // load() does not register again goes away. When it does not build,
    // the old module keeps running.
    static RfResult RF_CALL sectionReload(void* user, const RfScriptInfo* info, const char*, size_t) {
        Host* h = static_cast<Host*>(user);
        Section* old = h->section(info->script);
        if (!old) return sectionLoad(user, info);
        Section fresh;
        fresh.module = h->buildSection(*info, fresh);
        if (!fresh.module) return RF_ERROR_PARSE;
        rfas::copyGlobals(old->module, fresh.module);
        asIScriptModule* before = old->module;
        *old = fresh;
        h->callSection(*old, "void load()");
        before->Discard();
        h->log("reloaded " + fresh.name);
        return RF_SUCCESS;
    }

    // An action for a section: call the script function of its name.
    static RfResult RF_CALL sectionCall(void* user, const RfScriptInfo* info, RfNode instance, const RfAction* action) {
        Host* h = static_cast<Host*>(user);
        Section* s = h->section(info->script);
        if (!s) return RF_EMPTY;
        std::string name(action->name ? action->name : "", action->nameLength);
        asIScriptFunction* fn = s->module->GetFunctionByName(name.c_str());
        if (!fn) return RF_EMPTY;
        // void f(), void f(const Action &in), void f(Node), void f(Node, const Action &in)
        int nodeType = h->engine->GetTypeIdByDecl("Node");
        int actionType = h->engine->GetTypeIdByDecl("Action");
        asUINT count = fn->GetParamCount();
        int types[2] = {0, 0};
        for (asUINT i = 0; i < count && i < 2; i++) fn->GetParam(i, &types[i]);
        bool fits = count == 0 || (count == 1 && (types[0] == nodeType || types[0] == actionType)) || (count == 2 && types[0] == nodeType && types[1] == actionType);
        RfScript id = s->id;
        if (!fits) {
            h->reportSection(*s, RF_SEVERITY_ERROR, 0, 0,
                             "the action '" + name + "' cannot call " + fn->GetDeclaration() + ": write it as void " + name + "(), (const Action &in), (Node self) or (Node self, const Action &in)");
            return RF_SUCCESS;
        }
        rfas::Holder holder;
        h->execute(
            fn,
            [&](asIScriptContext* c) {
                for (asUINT i = 0; i < count; i++) {
                    if (types[i] == nodeType)
                        c->SetArgObject(i, &instance);
                    else
                        rfas::setArg(c, i, *action, holder);
                }
            },
            {},
            [&](asIScriptContext* c) {
                if (Section* now = h->section(id)) h->reportFailure(*now, c, action->node);
            });
        return RF_SUCCESS;
    }
```

| function | what it does |
|---|---|
| `rfRegisterScriptHost(ctx, &info)` | register a host for the types in `info.types` (separated by spaces) |
| `rfUnregisterScriptHost(ctx, type)` | take it out. Its running sections are unloaded first. Call it before the language engine is shut down (`rfDestroyContext` calls no host) |
| `rfEnumerateScripts`, `rfGetScriptInfo` | the sections and what the library keeps of each (`RfScriptInfo`) |
| `rfReloadScript(ctx, script, text)` | reload from text. A text that the host refuses gives `RF_ERROR_PARSE` |
| `rfReportScriptDiagnostic`, `rfGetScriptDiagnostics` | problems of a section, with positions in its text |

What the C API adds to the registry:

- **An owner per section** (`RfScriptInfo.owner`). It is current during
  every callback of the host. So what the script registers (types,
  stylesheets, nodes, timers) belongs to its section. After `unload` the
  library destroys the owner: unloading a document or a component removes
  everything its script registered.
- **Reload is mark and sweep.** `reload` runs between `rfBeginOwnerReload`
  and `rfEndOwnerReload` of that owner. What the new code does not
  register again goes away. A type that is registered again keeps its id
  and its nodes, and a widget that failed gets another try. If `reload`
  returns an error, nothing is swept.
- **Owner functions work in the callbacks.** A host callback can call
  `rfSetProperty`, `rfLoadMarkup`, `rfRegisterType` and the rest: it is
  not a native widget callback.
- **Faults stay small**, as for plugins. A script widget that throws is
  stopped with `rfWidgetFail` (only that node), and the host reports the
  line with `rfReportScriptDiagnostic`.
- **Actions** go to the scripts in `rfNextAction`. The app sees only the
  actions that no script took.

**Rust** has the same registry (`renderfi::script`, re-exported at the
top): the trait `ScriptHost` and `ui.register_script_host`. A whole host
for a toy language, in which each line is a function:

```rust
// from: crates/renderfi/examples/guide_scripts.rs#host
/// A script host for a toy language. Each line is a function:
/// `NAME: add PROP NUMBER` adds a number to a prop of the component
/// instance the action came from.
#[derive(Default)]
struct StepHost {
    /// The functions of each loaded section.
    sections: Mutex<HashMap<ScriptId, Vec<Step>>>,
}

struct Step {
    name: String,
    prop: String,
    by: i64,
}

/// Build a text. Err: the problems, with the line in the text.
fn build(source: &str) -> Result<Vec<Step>, Vec<ScriptDiagnostic>> {
    let (mut steps, mut problems) = (Vec::new(), Vec::new());
    for (i, line) in source.lines().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            [] => {}
            [name, "add", prop, by] if name.ends_with(':') && by.parse::<i64>().is_ok() => {
                steps.push(Step { name: name.trim_end_matches(':').to_string(), prop: prop.to_string(), by: by.parse().unwrap() });
            }
            _ => problems.push(ScriptDiagnostic::error(i as u32 + 1, 1, "write `name: add prop number`")),
        }
    }
    if problems.is_empty() { Ok(steps) } else { Err(problems) }
}

impl ScriptHost for StepHost {
    fn load(&self, _ui: &mut Ui, section: &Arc<ScriptSection>) -> Result<(), Vec<ScriptDiagnostic>> {
        let steps = build(&section.source)?;
        self.sections.lock().unwrap().insert(section.id, steps);
        Ok(())
    }

    fn unload(&self, _ui: &mut Ui, section: &Arc<ScriptSection>) {
        self.sections.lock().unwrap().remove(&section.id);
    }

    fn reload(&self, ui: &mut Ui, section: &Arc<ScriptSection>, _old_source: &str) -> Result<(), Vec<ScriptDiagnostic>> {
        // a text that does not build returns its problems here, before
        // the old functions are replaced: the old code keeps running
        self.load(ui, section)
    }

    fn call(&self, ui: &mut Ui, section: &Arc<ScriptSection>, call: &ScriptCall) -> bool {
        // find the function, and let go of the lock before the UI is used
        let found = self.sections.lock().unwrap().get(&section.id).and_then(|steps| steps.iter().find(|s| s.name == call.name).map(|s| (s.prop.clone(), s.by)));
        let Some((prop, by)) = found else { return false }; // not ours: the action goes on
        // the state of one instance is in its props
        if let Ok(Value::Int(n)) = ui.get(call.instance, prop.as_str()) {
            let _ = ui.set(call.instance, prop.as_str(), n + by);
        }
        true
    }
}
```

Register it before the markup is loaded, and give the actions to the
scripts before the app handles them:

```rust
// from: crates/renderfi/examples/guide_scripts.rs#use
const PAGE: &str = r#"
<box style="flex-direction: column; gap: 8; padding: 16">
  <component name="step-counter" scoped props="count:int=0" style="flex-direction: row; gap: 8; align-items: center">
    <script type="text/x-steps">
      inc: add count 1
      big: add count 10
    </script>
    <text>{count}</text>
    <text class="inc" on-click="inc" style="padding: 4 10; background-color: #2c3e50">+1</text>
    <text class="big" on-click="big" style="padding: 4 10; background-color: #2c3e50">+10</text>
  </component>
  <step-counter id="a"/>
  <step-counter id="b" count="5"/>
</box>"#;

/// Register the host, then load markup that has a script of its type.
pub fn counters(ui: &mut Ui) -> Result<NodeId, Vec<Diagnostic>> {
    ui.register_script_host(&["text/x-steps"], Arc::new(StepHost::default())).expect("the type has no host yet");
    ui.load_markup(PAGE) // the host's load() runs in here, before the template is built
}

/// A click. The scripts take the actions that are theirs; the rest is the app's.
pub fn click(ui: &mut Ui, node: NodeId) -> Vec<Action> {
    let r = ui.layout(node).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    ui.run_script_actions(&mut actions);
    actions
}
```

The methods take `&self`. The reason: a host can be called again from
inside one of its own calls, for example by a script that loads markup
with a script section. Owners are a mechanism of the C API. A Rust host
keeps its own list of the things a section made, and removes them in
`unload`.

## Editor help: completion, hover and signature help

A code editor can show script code. An editor such as VS Code can open a
script file. Both ask the **host of the code** what fits at a place. The
host knows its language and the code that runs. renderfi only carries the
question and the answer. The error marks of the code do not change: they
are the section's diagnostics, and the app puts them into the editor.

| the editor asks | Rust (`ScriptHost`) | C (`RfScriptHostInfo`) | the answer |
|---|---|---|---|
| a completion list (a word starts, `.`, `::`, Ctrl+Space) | `complete` | `complete` | items with a kind, a detail, an insert text, a doc and `caret_back`, and where the replaced text starts |
| the doc of the thing under the pointer | `hover` | `hover` | a range of the text and a doc |
| signature help (`(` and `,`) | `signature` | `signature` | the declaration, the place of each parameter in it, the active parameter |

All three are optional. The question is `ScriptQuery` (C: `RfScriptQuery`).
It has the MIME type, the section (or 0 for a file) and the file. It also
has the whole text as the editor has it now, and the byte offset of the
place. The text can differ from the code that runs. A doc is rich text, as
in the code editor: a line is a paragraph, and three backticks start a code
block. A C host answers inside the callback with `rfAnswerScriptQuery`, one
call per item. Then it returns `RF_SUCCESS`, or `RF_EMPTY` for no answer.

**Script files.** A host names the file extensions of its script files
(`ScriptHost::extensions`, C: `RfScriptHostInfo.extensions`). The
AngelScript host names `as`. `Ui::script_type_of_file` finds the host of a
file. A query for a file goes to that host, with the path of the file.

**In the code editor.** `rf-complete` connects an editor to the host of the
code that the editor shows:

| | Rust | C |
|---|---|---|
| attach | `assist.attach_script(ui, editor, ScriptTarget::Section(id))` or `ScriptTarget::File(path)` | `rfCodeEditorAttachScript(ctx, editor, &info)` (a script, or a file) |
| answer the requests | `assist.handle(ui, editor, &event)` with each event | `rfCodeEditorNextEvent` answers them before the app gets them |
| ask without an editor | `ui.script_complete`, `ui.script_hover`, `ui.script_signature` | |

The live demo of the script hosts (`examples/scripting/live_editor.h`, used
by the AngelScript and the QuickJS host) attaches its editor like this:

```cpp
// from: examples/scripting/live_editor.h#attach-editor
        // the editor asks the host: completion, the doc beside the list and
        // on hover, signature help (rfCodeEditorNextEvent answers them)
        RfCodeEditorScriptInfo attach{};
        attach.sType = RF_STRUCTURE_TYPE_CODE_EDITOR_SCRIPT_INFO;
        attach.script = script;
        rfCodeEditorAttachScript(ui, editor, &attach);
```

**In other editors.** The language server of `rf-lsp` is
`rf_lsp::serve::run` (C: `rfRunLanguageServer`). It gives a script file the
answers of its host: completion, hover docs and signature help
(`textDocument/signatureHelp`). So an app that serves itself completes its
scripts against the code that runs. That is the API of its host, the
functions of its plugins, and the module built from the file. The
AngelScript host does it with `--language-server`:

```cpp
// from: examples/angelscript/host.cpp#language-server
// An editor (VS Code, Neovim) starts the host as its language server for .as
// files: completion, hover docs and signature help come from this engine,
// with the API of the bindings and the functions of the plugins. The
// plugin files given are loaded, so their own declarations complete too.
static int languageServer(const std::vector<std::string>& pluginFolders, const std::vector<std::string>& files) {
    Host h;
    h.quiet = true;
    if (!h.init()) return 1;
    for (const std::string& d : pluginFolders) h.loadNativePlugins(d);
    for (const std::string& f : files) h.load(f);
    return rfRunLanguageServer(h.ui) == RF_SUCCESS ? 0 : 1;
}
```

In VS Code, use an extension that starts a language server from a command.
Give it the files `*.as` and the command `rf_as_host --language-server
--plugins plugins`. Add the script files to load, so that their own
declarations complete too. In Neovim:

```text
vim.lsp.start({ name = "angelscript", cmd = { "rf_as_host", "--language-server" }, root_dir = vim.fn.getcwd() })
```

## Compile stages, defer and async

Some languages compile. Their host can build a text apart from starting it.
Such a host gives a **compile stage**. The engine then builds a section
into an **artifact**, on any thread. It keeps artifacts in a cache. It
gives the artifact to the host to start, on the owner thread. A host
without a compile stage does not change: `load` and `reload` build and
start in one step.

| | Rust | C |
|---|---|---|
| the compile stage | `ScriptHost::compiler` gives a `ScriptCompiler` | the `compile` callback (`thread=any`) |
| build a text | `ScriptCompiler::compile(job)` | `compile` with `RF_SCRIPT_COMPILE_SOURCE` |
| the artifact as bytes, for the cache | `ScriptCompiler::save` | `RfScriptArtifact.pData` from the same call |
| an artifact from bytes | `ScriptCompiler::restore` | `compile` with `RF_SCRIPT_COMPILE_CACHED` and `pCached` |
| start it | `ScriptHost::start(ui, section, artifact, old_source)` | `load` and `reload` get it in `RfScriptInfo.artifact` |
| an artifact that is not started | dropped | the `free` callback |
| a part of the cache key | `ScriptCompiler::version` | `RfScriptHostInfo.version` |

A compile stage can run on a worker thread while scripts run on the owner
thread. It must not touch code that runs. A C callback must not call the
library. Its problems come back with it (`Err` in Rust,
`RfScriptArtifact.pDiagnostics` in C). They become the section's
diagnostics with their lines, as from `load`.

A compiler in Rust, from the tests. Each line of the toy language is a
step, and the artifact is the list of steps:

```rust
// from: crates/renderfi/tests/script_stages.rs#compiler
impl ScriptCompiler for Compiler {
    fn version(&self) -> String {
        "steps 1".into()
    }

    fn compile(&self, job: &ScriptJob) -> Result<ScriptArtifact, Vec<ScriptDiagnostic>> {
        self.compiles.fetch_add(1, Ordering::SeqCst);
        self.threads.lock().unwrap().push(std::thread::current().id());
        if job.source.contains("slow") {
            std::thread::sleep(Duration::from_millis(150));
        }
        Ok(Box::new(Program(parse(&job.source)?)))
    }

    fn save(&self, artifact: &ScriptArtifact) -> Option<Vec<u8>> {
        let p = artifact.downcast_ref::<Program>()?;
        Some(p.0.iter().map(|s| format!("{}: add {} {}\n", s.name, s.prop, s.by)).collect::<String>().into_bytes())
    }

    fn restore(&self, _job: &ScriptJob, bytes: &[u8]) -> Option<ScriptArtifact> {
        self.restores.fetch_add(1, Ordering::SeqCst);
        Some(Box::new(Program(parse(std::str::from_utf8(bytes).ok()?).ok()?)))
    }
}
```

The host starts what the compiler made:

```rust
// from: crates/renderfi/tests/script_stages.rs#start
    fn compiler(&self) -> Option<Arc<dyn ScriptCompiler>> {
        Some(self.compiler.clone())
    }
    fn start(&self, _: &mut Ui, s: &Arc<ScriptSection>, artifact: ScriptArtifact, _old: Option<&str>) -> Result<(), Vec<ScriptDiagnostic>> {
        let program = artifact.downcast::<Program>().expect("the artifact of this host");
        self.running.lock().unwrap().insert(s.id, program.0);
        self.started.lock().unwrap().push(s.index);
        Ok(())
    }
```

### The cache of artifacts

If the compiler can save an artifact, the engine keeps it. The key is made
of the MIME type, the version of the compiler, and the text with its file
and first line. So the lines of a cached artifact are right. A later build
of the same text restores the artifact from the first place that has it:

1. Memory: a reload with a text that was built before, or a second
   document with the same component.
2. The assets: `rf-script-cache/KEY.rfsc`, made ahead of time (see below).
3. The cache folder: `ui.set_script_cache_dir(Some(dir))`
   (C: `rfSetScriptCacheDirectory`). The next start of the app takes the
   artifacts from there and compiles nothing.

If the bytes do not fit, the text is built again: `restore` gives None, or
the C callback returns a negative code. `ui.script_cache_stats()` counts
the builds and the restores.

### Ahead of time

A release build compiles the sections of its markup before it ships:

```sh
rf-bundle pack ui -o app.rfb --compile-scripts "out/angelscript/rf_as_host --compile-scripts"
```

`rf-bundle` runs the command of the app with the asset folder and an empty
folder. The app registers its hosts and calls `rfCompileScripts` (Rust:
`ui.compile_scripts_ahead()`). This builds every section of every markup
file and writes the artifacts. The bundle gets them under
`rf-script-cache/`, and the app starts the sections from them. When a
section does not build, the command stops and names the file and the line.

### defer and async

`<script>` uses the words of the web to say at which time it runs:

| markup | what happens |
|---|---|
| `<script type="...">` | It is built and started before the markup around it is built, as before. |
| `<script type="..." defer>` | A host with a compile stage builds it on a worker thread. The markup is built and shows meanwhile. After the build and after its markup is built, the section starts. It starts after the `defer` sections before it in the same document or component. A script of a document then gets `ready`. |
| `<script type="..." async>` | It is built the same way. It starts as soon as it is built, in any order. |

A section can be built in the background (`ui.script_building(id)`). Then
the actions of the nodes of its document or component **wait**. When it
starts, they go to it in their order. The actions that it has no function
for go on to the app. A host without a compile stage starts `defer` and
`async` sections right after their markup is built. Some sections
register the widget types of their own markup. Do not make them `defer` or
`async`: the markup is built before such a section runs.
`RfScriptInfo.timing` tells which kind a section is.

## Writing a host for a new language

The host for a language is about 150 lines on top of the language's
embedding API. The model is the part "script sections of markup" of
`examples/angelscript/host.cpp`. Step by step:

1. **Bind the API.** Give scripts the renderfi functions: a generated
   binding (an rf-gen emitter, see above), or a dynamic one from
   `docs/api.json`. Give scripts the context (`ui`).
2. **Register.** Call `rfRegisterScriptHost` with the MIME type of the
   language (`text/lua`, `text/javascript`, `module`). Do it before any
   markup is loaded.
3. **`load`.** Build `pScript->source` into a module, an environment or
   a closure of its own. Two sections must not see the globals of each
   other. Tell the compiler that the text starts at line `pScript->line`
   of `pScript->file`, or subtract that later. Report each compiler error
   with `rfReportScriptDiagnostic` (line and column in the section's
   text). If the text does not build, return a negative code. Then run
   the start code of the section (in the example: `void load()`). Keep
   the module in a map by `pScript->script`.
4. **`call`.** Look up a function named `pAction->name`. If there is no
   such function, return `RF_EMPTY`, and the action goes on. Else call it
   with the instance and the action. Catch a script error, report it with
   its line, and return `RF_SUCCESS`.
5. **`reload`.** Build the new text first. If it does not build, report
   why and return a negative code. Do not touch the old module. If it
   builds, copy the state the language can copy (globals of the same name
   and type). Then run the start code again and drop the old module.
6. **`unload`.** Run the end code of the section, then drop the module.
7. **Stop runaway scripts** with the language's own hook (a line or
   instruction callback), and report them like errors.
8. **Sandboxed documents.** If `pScript->document` is not 0, the script
   comes from a document that is not trusted. Give it only what
   `rfGetDocumentCapabilities` lists. With no list, give it nothing but
   its own nodes. See Security below.
9. **Shut down.** `rfUnregisterScriptHost` first, then `rfDestroyContext`,
   then the language engine.
10. **Editor help.** Answer `complete`, `hover` and `signature` from the
    language's own knowledge of the code that runs, and name the extension
    of the script files. See [editor help](#editor-help-completion-hover-and-signature-help).
11. **A compile stage**, if the language compiles: `compile` (any thread)
    with bytes for the cache, `free`, and `version`. See
    [compile stages](#compile-stages-defer-and-async).

The skill `add-script-language` has a checklist of all of it for a C#, Lua
or JavaScript host.

The engine side needs no change for a new language. No core crate
depends on a host.

## Security

- **Trusted markup** (`load_markup`, `rfLoadMarkup`, `rfLoadComponents`)
  is the app's own. Its script sections run with the rights of the host.
- **Documents that are not trusted** (`load_document`, `rfLoadDocument`)
  run **no script by default**. A `<script>` in such a document is an
  error, the host never sees the text, and the container stays empty.
- A policy can allow script types by name:
  `DocumentPolicy::untrusted().allow_script("text/angelscript")`
  (C: `RfDocumentPolicy.scripts`, MIME types separated by spaces). The
  type still needs a registered host.
- An allowed script is written inside the `<script>` element. `src`
  loads no file in a document.
- renderfi cannot limit what script code does: only the host can. The
  host sees which document a section is in (`ScriptSection::document`,
  `RfScriptInfo.document`). It also sees what the policy lets the script
  use (`ui.document_capabilities(node)`, `rfGetDocumentCapabilities`).
  If a host cannot keep a script inside those rights, do not allow its
  type in a policy.
- Actions of such a document go to its scripts first. An action that no
  script takes still needs to be in the policy's action list to reach
  the app.

## The AngelScript host

`examples/angelscript/host.cpp` is about 1400 lines of C++ (almost half of it the test). It:

- embeds AngelScript with the `string`, `array`, math and `throw` add-ons,
  registers the generated API, and gives scripts `Context@ ui` and `print`;
- builds a shell with a box `host-main` for the scripts' UI. `rfEnableWidgets`
  gives it the same look as the Rust apps (the default skin, its theme
  colors, the dock's tabs and drag preview); a script picks another skin
  with `ui.styles.setSkin(RF_SKIN_HARBOR)` and the light side with
  `ui.styles.setSkinScheme(RF_SKIN_SCHEME_LIGHT)`. Scripts style their own UI with
  the theme variables (`var(--rf-panel)`, `var(--rf-accent)`, ...), as
  `modeler.as` does;
- loads each script file as a **plugin**: an owner (`rfCreateOwner`), a
  module, then the script's `void load()` with the owner current;
- is the script host for `text/angelscript` (`rfRegisterScriptHost`). Each
  `<script>` section of markup is a module of its own. See
  [script sections in the AngelScript host](#script-sections-in-the-angelscript-host).
- gives every action (`rfNextAction`) to every plugin's
  `void onAction(const Action &in)`;
- aborts a script call that runs longer than 2 seconds (a line callback);
- turns compiler errors and script exceptions into diagnostics
  (`rfReportDiagnostic`) with the file and the line;
- answers the editor help of its code: completion, hover docs and
  signature help, with help to write native widgets (completion.cpp);
- has a compile stage: a section becomes a module on any thread, and its
  bytecode is the artifact of the cache;
- runs the checklist of native widgets on the widget classes of the live
  demo, and shows the problems in its editor.

Build and run it (Linux):

```sh
scripts/build_angelscript_example.sh            # C library, AngelScript, the host; then the test
out/angelscript/rf_as_host --window examples/angelscript/scripts/hello.as
out/angelscript/rf_as_host --window examples/angelscript/scripts/modeler.as examples/angelscript/scripts/plugin.as
out/angelscript/rf_as_host --window --live examples/angelscript/live/counter.rfml    # the live-script demo
out/angelscript/rf_as_host --language-server examples/angelscript/scripts/widget.as  # for an editor: stdin and stdout
out/angelscript/rf_as_host --compile-scripts ui out/scripts                           # the sections of ui/, ahead of time
```

On Windows (cmd.exe; in PowerShell use the `.ps1` file):

```bat
scripts\build_angelscript_example.cmd
out\angelscript\rf_as_host.exe --window examples\angelscript\scripts\hello.as
```

The build script gets AngelScript with `scripts/bootstrap_angelscript.sh`:
the official SDK zip, pinned with its SHA-256 in
`third_party/angelscript.lock`, unpacked into `third_party/angelscript`
(git-ignored, never in git, no submodule). AngelScript is under the zlib
license (AngelCode Scripting Library, Andreas Jönsson): free to use and
change, also in closed products; altered sources must say so.

**macOS:** the same script works with Xcode's command line tools (`clang++`,
`curl`, `unzip`); change the link line to drop `-ldl` if your SDK complains,
and add `-framework` flags as the C examples do. **Windows:**
`scripts\build_angelscript_example.cmd` (or `.ps1`) does the same with
Visual Studio's compiler (`clang-cl`, else `cl`), which it finds by itself;
`scripts\bootstrap_angelscript.cmd` gets AngelScript. It takes the same
options (`--no-test`, `--no-cargo`, `--no-fetch`) and gives the same exit
codes. Two things are different: AngelScript is always built with
`/DAS_MAX_PORTABILITY` (its native calling conventions need an assembler
file with MSVC, and the bindings use only the generic one), and the system
libraries to link (`ws2_32.lib`, `userenv.lib`, `ntdll.lib`, `bcrypt.lib`
and more) come from rustc's `--print native-static-libs`.

## The example scripts

| script | what it shows |
|---|---|
| `hello.as` | markup, a button and a counter; `onAction`; a script error (the Crash button) becomes a diagnostic and the host goes on |
| `widget.as` | a native widget class (`class Meter : NativeWidget`) with `measure`, `paint`, `event` and `access`, registered with `ui.engine.types.registerWidget(info, "Meter")`; it throws when its `fail` property is set |
| `plugin.as` | an editor plugin: a dock panel (a new area under the editor's properties, so it adds to the editor and hides nothing), a menu item and a property grid for a type the script defines; unloading removes all of it |
| `modeler.as` | the start of a modeler: a dock with an outliner (tree-view), a 3D viewport (a render target with a scene: one cube mesh drawn per object, the selection outlined) and a property panel; selecting in the outliner shows the object, edits in the panel change the scene |

### Script sections in the AngelScript host

A `<script type="text/angelscript">` section is built into a module of its
own. What it can define (all optional):

| function | when it runs |
|---|---|
| `void load()` | after every load and reload, before the markup around the script is built. Register widget types here |
| `void unload()` | before the section is unloaded |
| `void NAME()`, `void NAME(const Action &in)`, `void NAME(Node self)`, `void NAME(Node self, const Action &in)` | for the action `NAME` (`on-click="NAME"`). `self` is the component instance, and null in a script of a document |
| `void ready(const Action &in a)` | in a script of a document: the tree is built, and `a.node` is the root |

The module's line numbers are the lines of the `.rfml` file (the host gives
AngelScript the line where the text starts). A compiler error and a script
exception become diagnostics of the section, with the line. A reload copies
the globals of the same name and type into the new module, like for plugin
files. An exception in a method of a script widget stops only that widget.
`rfas::setErrorHook` gives the host the failed script context, and the host
reports the line to the section.

### The live-script demo

```sh
out/angelscript/rf_as_host --window --live examples/angelscript/live/counter.rfml
```

`examples/angelscript/live/counter.rfml` is a components file with one
component, `live-counter`. Its script section has two parts: the functions
`inc` and `reset` for the buttons, and a widget class `Gauge` that the
script draws itself (`<live-gauge>` in the template). The host shows two
instances next to a code editor with the script.

- **Typing applies the text.** Each change of the editor starts a timer of
  250 ms again (`rfSetTimer` with the same name). After the pause the host
  calls `rfReloadScript` with the editor's text. The counters keep their
  counts: the state is in the props of the instances.
- **A text that does not build** shows in the editor: a squiggle under the
  line with the compiler's message, a red dot in the gutter, and the first
  problem below the preview. The old code keeps running.
- **An error while the script runs** points at its line the same way. An
  exception in `Gauge.paint` stops only that gauge: the other instance
  paints on, and the buttons of both still work. The next text that builds
  registers the type again and the gauge comes back.
- **The `.rfml` file can change too.** Save it from another editor: the
  template is built again. If the text of the script section changed, the
  section is reloaded and the code editor shows the new text.

The QuickJS host has the same demo in TypeScript
(`rf_qjs_host --window --live examples/quickjs/live/counter.rfml`, see
[typescript.md](typescript.md#live-editing)). Both hosts share its code,
`examples/scripting/live_editor.h`: it uses only the C API.

### Native widgets in script

```angelscript
class Meter : NativeWidget {
    int value = 3;
    void paint(Widget@ w, Painter@ p) {
        WidgetState s = w.getState();
        p.rect(Rect(0, 0, s.width, s.height), 6, 0xFF1B1F24);
    }
    bool event(Widget@ w, const WidgetEvent &in e) { ... }
}

TypeCreateInfo info;
info.name = "level-meter";
info.base = "box";
ui.engine.types.registerWidget(info, "Meter");
```

The methods are the callback fields of `RfNativeWidgetInfo` and
`RfNativeWidgetInspectInfo` by name (`measure`, `paint`, `event`, `cursor`,
`propsChanged`, `access`, `layout`, `inspect`, `setRegion`); `as.predefined`
lists their exact signatures under `interface NativeWidget`. Each one is
optional: a missing method is a NULL callback, so only a class with
`layout` places its children itself. `void create(Widget@)` runs once for
each new node. The glue makes one object of the class per node and releases
it with the node.

`bool takesText()` is not a callback. Return `true` from it when the widget
takes typed text (a code editor, a terminal): the app loop then passes typed
text to the focused widget, turns the input method on, and keys are not app
shortcuts. The glue calls it once, on a temporary object, when
`registerWidget` runs, and sets `RfNativeWidgetInfo.takesText`. No method, or
a method that throws: `false`.

A widget method that keeps its `Painter@` (or `Widget@`) and uses it after
the callback gets a script exception, not a crash (the test checks it).
A script exception in a widget method calls `rfWidgetFail`: that node gets
no more callbacks (it draws nothing) and a diagnostic names the owner, the
node, the type, the callback and the script line. Registering the type
again (a hot reload) brings it back.

### Editor help in the AngelScript host

`examples/angelscript/completion.cpp` answers the `complete`, `hover` and
`signature` questions of the host. It is the part that a host of another
language writes again for its language. Its answers come from three places:

- **The engine.** AngelScript's reflection gives the object types with
  their methods and properties, the global functions and properties, the
  enums and the funcdefs. That includes the functions that native plugins
  added while the app runs (`gaugeSetLevel`).
- **The module** that was built from the code last: its classes, functions
  and globals.
- **A scanner of the text** as the editor has it now. It finds the classes
  with their fields and methods, the functions and the globals, and the
  parameters and local variables of the function at the place. It follows
  chains such as `ui.querySelector(root, "#a").` and `w.getState().`, and it
  knows `this` and `Enum::`.

The docs of the API come from the spec. The generated binding has a table
of them: `rfas::doc("Context::setProperty")`. The host adds the docs of its
own names (`ui`, `print`) and of the plugin functions. Signature help finds
the call around the place, also a constructor such as `Rect(`.

```cpp
// from: examples/angelscript/host.cpp#editor-help
    static RfResult RF_CALL assistComplete(void* user, const RfScriptQuery* q) {
        Host* h = static_cast<Host*>(user);
        std::string text(q->text, q->textLength);
        ascomplete::List list = ascomplete::complete(h->scopeOf(*q), text, q->offset, (char)q->trigger);
        for (const ascomplete::Item& i : list.items) {
            RfScriptAnswer a = answer(RF_SCRIPT_ANSWER_ITEM);
            a.itemKind = itemKind(i.kind);
            a.label = i.label.data();
            a.labelLength = i.label.size();
            a.detail = i.detail.data();
            a.detailLength = i.detail.size();
            a.insert = i.insert.data();
            a.insertLength = i.insert.size();
            a.doc = i.doc.data();
            a.docLength = i.doc.size();
            a.start = list.start;
            a.caretBack = (uint32_t)i.caretBack;
            rfAnswerScriptQuery(h->ui, &a);
        }
        return list.items.empty() ? RF_EMPTY : RF_SUCCESS;
    }

    static RfResult RF_CALL assistHover(void* user, const RfScriptQuery* q) {
        Host* h = static_cast<Host*>(user);
        ascomplete::Hover hv;
        if (!ascomplete::hover(h->scopeOf(*q), std::string(q->text, q->textLength), q->offset, hv)) return RF_EMPTY;
        RfScriptAnswer a = answer(RF_SCRIPT_ANSWER_HOVER);
        a.doc = hv.text.data();
        a.docLength = hv.text.size();
        a.start = hv.start;
        a.end = hv.end;
        return rfAnswerScriptQuery(h->ui, &a);
    }

    static RfResult RF_CALL assistSignature(void* user, const RfScriptQuery* q) {
        Host* h = static_cast<Host*>(user);
        ascomplete::Signature sig;
        if (!ascomplete::signature(h->scopeOf(*q), std::string(q->text, q->textLength), q->offset, sig)) return RF_EMPTY;
        std::vector<uint32_t> ranges;
        for (auto& p : sig.params) {
            ranges.push_back((uint32_t)p.first);
            ranges.push_back((uint32_t)p.second);
        }
        RfScriptAnswer a = answer(RF_SCRIPT_ANSWER_SIGNATURE);
        a.label = sig.label.data();
        a.labelLength = sig.label.size();
        a.doc = sig.doc.data();
        a.docLength = sig.doc.size();
        a.pParamRanges = ranges.data();
        a.paramRangeCount = (uint32_t)ranges.size();
        a.activeParam = (uint32_t)sig.active;
        return rfAnswerScriptQuery(h->ui, &a);
    }
```

### Help for native widgets

The hard part of a widget in script is to know what to write. The editor
helps in four ways:

- **Missing callbacks.** In a class that implements `NativeWidget`, the
  callbacks that the class does not have yet complete with their full
  declarations and docs. An item puts in a method skeleton, with the caret
  in its body.
- **Implement missing members.** The first item of that list puts in a
  skeleton of every callback that is missing. It is a command, so it shows
  for any word. `ascomplete::missingMembers` gives the same text to a menu.
- **New native widget.** At the top level of a script this item puts in a
  widget class and its registration that build and run. It keeps every
  rule of the checklist.
- **What the engine does.** The pointer on a callback, or on a method of
  `Widget@`, shows its doc. The docs say what the engine does already. It
  gives the focus on a press and with Tab, and CSS draws the focus ring. It
  handles disabled and inert, user-select and copy, and the cursor. The
  edit keys come as commands, and the node is in the accessibility tree.
  The class only adds what is its own.

**The checklist in the editor.** The live demo checks each text that
builds. It runs the checklist of native widgets (`rfCheckNativeWidgets`) on
the widget classes of the section. Each problem is a warning of the section at the
line of the callback that the rule is about. A class without that callback
gets the warning at its class line.

```cpp
// from: examples/angelscript/host.cpp#checklist
    // Run the checklist on the widget classes of a section; their problems
    // become warnings of the section at the lines of the class. Returns how
    // many problems there are.
    int checkSection(RfScript id) {
        Section* s = section(id);
        if (!s) return 0;
        RfScriptInfo info{};
        if (rfGetScriptInfo(ui, id, &info) != RF_SUCCESS) return 0;
        std::string text(info.source, info.sourceLength);
        std::vector<ascomplete::WidgetClass> classes = ascomplete::widgetClasses(text);
        asIScriptFunction* load = s->module->GetFunctionByDecl("void load()");
        if (classes.empty() || !load) return 0;
        // the types of the classes: only they are checked
        std::string types;
        for (const ascomplete::WidgetClass& c : classes) {
            std::string t = typeOfClass(text, c.name);
            if (!t.empty()) types += (types.empty() ? "" : " ") + t;
        }
        if (types.empty()) return 0;
        CheckRun run{this, load};
        RfWidgetCheckInfo ci{};
        ci.sType = RF_STRUCTURE_TYPE_WIDGET_CHECK_INFO;
        ci.setup = checkSetup;
        ci.userData = &run;
        ci.types = types.data();
        ci.typesLength = types.size();
        uint32_t count = 0;
        RfContext app = ui;
        RfResult r = rfCheckNativeWidgets(app, &ci, &count, nullptr);
        ui = app;
        if (r < 0) return 0;
        std::vector<RfWidgetProblem> problems(count);
        if (count) rfCheckNativeWidgets(ui, &ci, &count, problems.data());
        for (uint32_t i = 0; i < count; i++) {
            std::string type(problems[i].type, problems[i].typeLength);
            // the class of the type, and the line of the callback the rule is about
            const ascomplete::WidgetClass* cls = &classes[0];
            for (const ascomplete::WidgetClass& c : classes)
                if (typeOfClass(text, c.name) == type) cls = &c;
            int line = cls->line;
            std::string method = methodOf(problems[i].rule);
            for (auto& m : cls->methods)
                if (m.first == method) line = m.second;
            std::string message = "the checklist of native widgets: <" + type + "> (class " + cls->name + ") breaks the " + ruleName(problems[i].rule) +
                                  " rule: " + std::string(problems[i].message, problems[i].messageLength);
            RfScriptDiagnostic d{};
            d.sType = RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC;
            d.severity = RF_SEVERITY_WARNING;
            d.line = (uint32_t)line;
            d.message = message.data();
            d.messageLength = message.size();
            rfReportScriptDiagnostic(ui, id, &d);
        }
        return (int)count;
    }
```

### The compile stage of the AngelScript host

The host builds a section into a module in its `compile` callback. Its
bytecode is the artifact that the cache keeps, and `RF_SCRIPT_COMPILE_CACHED`
loads it again. One build runs at a time. A build runs no script code: the
engine property `asEP_INIT_GLOBAL_VARS_AFTER_BUILD` is off, and `load`
makes the globals (`ResetGlobalVars`). So a build on a worker thread touches
nothing that runs. A thread of renderfi that only compiled calls
`asThreadCleanup`.

```cpp
// from: examples/angelscript/host.cpp#compile-stage
    static RfResult RF_CALL sectionCompile(void* user, const RfScriptCompileInfo* info, RfScriptArtifact* out) {
        Host* h = static_cast<Host*>(user);
        // what is handed out stays valid until the next compile on this thread
        static thread_local std::vector<uint8_t> bytes;
        static thread_local CompileSink sink;
        sink = CompileSink{};
        sink.firstLine = (int)info->line;
        std::string file = info->fileLength ? std::string(info->file, info->fileLength) : "script";
        std::string name = "section" + std::to_string(info->script) + "#" + std::to_string(++h->moduleCount_);
        int r = 0;
        asIScriptModule* m = nullptr;
        {
            std::lock_guard<std::mutex> lock(h->compileLock);
            m = h->engine->GetModule(name.c_str(), asGM_ALWAYS_CREATE);
            t_sink = &sink;
            (info->mode == RF_SCRIPT_COMPILE_CACHED ? h->cachedBuilds : h->sourceBuilds)++;
            if (info->mode == RF_SCRIPT_COMPILE_CACHED) {
                ByteStream in;
                in.data.assign(info->pCached, info->pCached + info->cachedSize);
                r = m->LoadByteCode(&in);
            } else {
                // the line offset makes the module's lines the lines of the file
                r = m->AddScriptSection(file.c_str(), info->source, info->sourceLength, (int)info->line - 1);
                if (r >= 0) r = m->Build();
            }
            t_sink = nullptr;
            if (r >= 0 && info->mode == RF_SCRIPT_COMPILE_SOURCE) {
                ByteStream o;
                if (m->SaveByteCode(&o) >= 0) bytes = std::move(o.data);
                else bytes.clear();
            }
            if (r < 0) m->Discard();
        }
        // a thread of renderfi that only compiled: AngelScript's data of it goes
        if (std::this_thread::get_id() != h->ownerThread) asThreadCleanup();
        if (r < 0) {
            for (size_t i = 0; i < sink.diags.size(); i++) {
                sink.diags[i].message = sink.messages[i].data();
                sink.diags[i].messageLength = sink.messages[i].size();
            }
            out->pDiagnostics = sink.diags.data();
            out->diagnosticCount = (uint32_t)sink.diags.size();
            return RF_ERROR_PARSE;
        }
        if (info->mode == RF_SCRIPT_COMPILE_SOURCE && !bytes.empty()) {
            out->pData = bytes.data();
            out->dataSize = bytes.size();
        }
        out->artifact = new BuiltSection{m};
        return RF_SUCCESS;
    }

    // A module that was never started (it may come on any thread): it is
    // discarded on the owner thread, at the next load or when the host ends.
    static void RF_CALL artifactFree(void* user, void* artifact) {
        Host* h = static_cast<Host*>(user);
        BuiltSection* b = static_cast<BuiltSection*>(artifact);
        std::lock_guard<std::mutex> lock(h->discardLock);
        h->toDiscard.push_back(b->module);
        delete b;
    }
```

`rf_as_host --compile-scripts ASSETS OUT` builds the sections of an asset
folder ahead of time, for `rf-bundle pack --compile-scripts`.

## The QuickJS host: JavaScript and TypeScript

`examples/quickjs` is the second host made this way, on QuickJS
(quickjs-ng). [typescript.md](typescript.md) has all of it; in short:

- rf-gen writes `bindings/quickjs/renderfi_qjs.cpp` (the glue: the groups
  are objects, `ui.styles.set(...)`, `node.set("text", "Hi")`) and
  `bindings/quickjs/renderfi.d.ts` (the API as TypeScript declarations with
  the docs of the spec, for VS Code and for the host's completion). Enums
  are strings, structs plain objects, `async=` functions also give Promises.
- The host takes `text/typescript` and `text/javascript` sections. Each is
  an ES module; modules import each other by path. An action calls the
  top-level function of its name with the instance and the action.
- TypeScript is stripped, not compiled: types become spaces, so the lines
  of the JavaScript are the lines of the file. What needs code of its own
  (parameter properties, namespaces with values, decorators) is refused
  with its line.
- The compile stage strips and compiles a section to bytecode on any
  thread; the cache keeps it; `--compile-scripts` builds ahead of time.
- A hot reload keeps the top-level `let` and `var` of a module.
- Promise jobs run after each call into script and once per frame, never
  inside the library. `fetch`, `AbortController` (a cancel group),
  `setTimeout` and `console` are there.
- Completion, hover and signature help come from `renderfi.d.ts`, the
  host's `host.d.ts` and the file's own declarations (QuickJS keeps no
  types).

The registration, like the AngelScript host's:

```cpp
// from: examples/quickjs/host.cpp#register-script-host
    // the script host of markup: <script type="text/typescript"> and JavaScript sections
    RfScriptHostInfo hi{};
    hi.sType = RF_STRUCTURE_TYPE_SCRIPT_HOST_INFO;
    hi.types = kScriptTypes; // "text/typescript ... text/javascript ... module"
    hi.typesLength = std::strlen(kScriptTypes);
    hi.userData = this;
    hi.load = sectionLoad;     // start a built module (or build it now)
    hi.unload = sectionUnload; // unload(), then drop the module
    hi.reload = sectionReload; // a new text: the new module gets the old `let`s
    hi.call = sectionCall;     // an action: the top-level function of its name
    hi.extensions = "ts js mts mjs"; // editors and the language server ask this host
    hi.extensionsLength = std::strlen(hi.extensions);
    hi.complete = assistComplete;   // completion from renderfi.d.ts and the file's own declarations
    hi.hover = assistHover;
    hi.signature = assistSignature;
    hi.compile = sectionCompile; // strip the types and compile to bytecode, on any thread
    hi.free = artifactFree;
    hi.version = version_.data();
    hi.versionLength = version_.size();
    if (rfRegisterScriptHost(ui, &hi) < 0) return false;
```

The compile stage:

```cpp
// from: examples/quickjs/host.cpp#compile-stage
// The compile stage: strip the types, compile the module to bytecode in a
// runtime of its own (any thread), and give the bytes to the cache. A
// build runs no script code, so a worker thread touches nothing that runs.
RfResult RF_CALL Host::sectionCompile(void* user, const RfScriptCompileInfo* info, RfScriptArtifact* out) {
    Host* h = static_cast<Host*>(user);
    static thread_local std::vector<uint8_t> bytes;
    std::lock_guard<std::mutex> lock(h->compileLock);
    auto b = std::make_unique<Built>();
    if (info->mode == RF_SCRIPT_COMPILE_CACHED) {
        h->cachedBuilds++;
        if (!Built::restore(info->pCached, info->cachedSize, *b)) return RF_ERROR_PARSE;
        out->artifact = b.release();
        return RF_SUCCESS;
    }
    h->sourceBuilds++;
    RfScriptInfo fake{};
    fake.script = info->script;
    fake.file = info->file;
    fake.fileLength = info->fileLength;
    std::vector<BuildProblem> problems;
    std::string type(info->type, info->typeLength);
    if (!build(std::string(info->source, info->sourceLength), isTypeScript(type), sectionName(fake, ++h->moduleCount_), (int)info->line, *b, problems)) {
        diagsOf(problems);
        out->pDiagnostics = t_diags.data();
        out->diagnosticCount = (uint32_t)t_diags.size();
        return RF_ERROR_PARSE;
    }
    bytes = b->save();
    out->pData = bytes.data();
    out->dataSize = bytes.size();
    out->artifact = b.release();
    return RF_SUCCESS;
}

// An artifact that was never started (any thread): only memory.
void RF_CALL Host::artifactFree(void*, void* artifact) { delete static_cast<Built*>(artifact); }
```

## Plugins and hot reload

Each plugin has an owner. What it registers while its owner is current —
nodes from markup, dock panels and menu items (they are nodes), types,
stylesheets, schemas, images, render targets, meshes, timers — belongs to
it. **Unload** calls the script's `void unload()` and then `rfDestroyOwner`:
everything goes, dock panels leave their dock first.

**Hot reload** (the host reloads a file when its time changes):

1. compile the file into a new module; when it does not build, the errors
   become diagnostics and the old code keeps running;
2. copy the old module's globals into the new one, by name and type
   (numbers, bools, strings, registered value types and arrays of them;
   not script class objects, whose types belong to the old module);
3. `rfBeginOwnerReload`, the new `load()` with the owner current,
   `rfEndOwnerReload`: what `load()` did not register again goes away;
4. drop the old module.

`load()` must therefore find its nodes first (`ui.getNodeById`) and make
them only when they are missing; then panels stay where the user docked
them, with their scroll positions and widget state. A widget type that is
registered again keeps its type id; each of its nodes moves to the new
class at its next callback, and the fields of the same name and type are
copied from the old object. In the test, a meter at level 4 that failed is
fixed by editing the script, comes back, and a click makes it 5.

### Native plugins in the AngelScript host

`rf_as_host --plugins DIR a.as` loads the native plugins of a folder
(`rfLoadPlugins`) before the scripts. Their widget types work in markup by
name. Their functions come from the registry (`rfEnumerateFunctions`) with
their argument types, and the host binds each one as a global script
function in a config group of its own: `rfGaugeSetLevel` of the gauge
plugin is `gaugeSetLevel(Node node, double level)`. One generic trampoline
(`callPluginFunction` in `examples/angelscript/host.cpp`) turns the
arguments into values and calls the plugin. A hot reload of the plugin puts
the new code under the same declaration, so a script keeps working; after
an unload a call is a script error, and the declaration goes once no
script uses it. See [plugins.md](plugins.md#dynamic-mode-the-function-registry).

## The headless test

`out/angelscript/rf_as_host --test examples/angelscript/scripts` runs the
scripts without a window (render targets stand in for the screen, so script
widgets paint) and checks: the counter counts; an edited `hello.as` reloads
with the count kept and the same button node; a script error and a build
error become diagnostics while the host goes on; a forced exception in a
widget's `paint` becomes a diagnostic and stops that widget only; fixing the
script brings it back with its state; the plugin's panel and menu item are
docked, kept over a reload, removed on unload and back on load.

It also checks script sections. A document with a script:

- `ready` runs, and an action calls a script function.
- A script error names the line of the markup.
- `rfReloadScript` keeps the globals. A broken text is refused, and the
  old code runs on.
- The section goes with its document.

The live demo:

- Both counters count through the script.
- A changed `.rfml` file keeps an unchanged script running, and reloads a
  changed one.
- A typed text is applied after the pause.
- A compiler error is at its line in the editor, and its diagnostic names
  the line of the `.rfml` file.
- An error in the gauge's `paint` stops that gauge only. A fixed text
  brings it back.

Native plugins (when `RF_AS_PLUGINS` names a folder; the build script
builds the gauge plugin of `examples/plugins/gauge` into it):

- A script uses the plugin's widget and calls `gaugeSetLevel` and
  `gaugeGetLevel`.
- After a hot reload of the plugin the script calls the new code.
- After an unload the widget is gone, and a call is a script error that
  says the plugin is not loaded.

Editor help and the compile stage:

- `ui.` lists the methods of `Context` with the docs of the spec. A chain
  (`ui.querySelector(...).`), a local variable, a parameter, `this.`,
  `Result::` and the globals of the text complete. Nothing completes in a
  comment or a string.
- The functions of a native plugin complete, with their docs and signature
  help.
- Hover shows the doc of a method, of `ui`, and of a widget callback with
  what the engine does. Signature help knows the active parameter.
- In a widget class the missing callbacks complete as skeletons. "Implement
  missing members" puts in all of them, and the class builds and registers.
  The "New native widget" template builds, runs and keeps every rule of the
  checklist.
- The checklist finds a widget that has no name for screen readers and one
  that keeps the Tab key, at their lines.
- Typing a dot in the live editor shows the list of the host.
- A second start takes the bytecode from the cache folder. A changed text
  is compiled again.
- A `<script defer>` section starts after its build. Two clicks wait for it
  and run after the start. A compile error in the background is a
  diagnostic with its line.
- Artifacts made ahead of time start a section without a compile.

The Rust test then starts `rf_as_host --language-server` and asks it for a
completion list, the missing callbacks, signature help and a hover doc, as
an editor does.

`cargo test -p rf-gen` runs it (`tests/angelscript_host.rs`) when a C++
compiler, `third_party/angelscript` and a current
`target/release/librenderfi_c.a` are there; else it prints `skipped:` with
what is missing. It never downloads anything and never runs cargo.

## Limits and next steps

- The scanner of completion.cpp reads one file. It does not choose an
  overload by the types of the arguments, and of the templates it knows
  `array<T>`.

- AngelScript keeps value types (`Value`, `Rect`, `string`, ...) on its
  own stack, which is aligned to 4 bytes. x86-64 and 64-bit ARM read such
  data fine (AngelScript's own `string` lives with the same rule); a CPU
  that traps on unaligned 8-byte loads would need the structs on the heap.
- Undo steps do not belong to owners: a plugin clears its own steps before
  it goes (see the audit, docs/reviews/2026-11-28-c-api-audit.md).
- Script class objects in globals are not carried over a reload (their
  type is the old module's); keep plugin state in plain fields or save it
  in `unload()`.
- A capability list per plugin (which functions a plugin may call) belongs
  in the host's glue; the plan is to tag functions in the spec and let each
  generated host check them.
- The modeler script is a start: picking in the viewport, gizmos, undo
  (`ui.undoPush` takes a script function) and a timeline (not in the C API
  yet) are the next pieces.
