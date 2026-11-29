# Scripting: generated bindings, the AngelScript host, plugins and hot reload

renderfi has no script language inside. The core and the C library
(`rf-capi`) only offer what any binding needs: a C API described by one
spec (`spec/renderfi.rfspec`), owners for plugins, hot reload, diagnostics
and time budgets. A script language is added from outside, in two parts:

1. **A binding emitter in `crates/rf-gen`.** It reads the spec and writes
   the glue for one language. Nothing in it is written per function, so a
   new function in the spec reaches the scripts after `cargo run -p rf-gen`.
2. **A host.** A program (or a library of yours) that embeds the language,
   compiles the generated glue and loads scripts. The example host is in
   `examples/angelscript`. No core crate depends on it.

AngelScript is the first language done this way. The plan for the others
(a second small language, then QuickJS for JavaScript and TypeScript) is in
[../scripting.md](../scripting.md).

## How the bindings are generated

`cargo run -p rf-gen` writes, among the other outputs:

| file | what it is |
|---|---|
| `bindings/angelscript/renderfi_as.h` | what a host calls: `rfas::registerApi(engine)`, `rfas::shutdown`, `rfas::describe`, `rfas::report`, `rfas::copyGlobals`, `rfas::setArg` |
| `bindings/angelscript/renderfi_as.cpp` | the glue for every function, struct, enum, flag and callback type, and the registration |
| `bindings/angelscript/as.predefined` | the API as script declarations with their docs, for editors (the AngelScript language server angel-lsp reads a file of this name) |

`cargo run -p rf-gen -- --check` fails when one of them is stale, like for
every other output. The rules live at the top of
`crates/rf-gen/src/emit_angelscript.rs`. In short:

| C (spec) | AngelScript |
|---|---|
| `RfContext`, `RfWindow`, `RfApp` | reference types `Context@`, ... owned by the host |
| `RfWidget`, `RfPainter`, `RfTextLayout`, the handles marked `own=callback` | reference types that are valid only during the callback that gave them. The glue checks every use and throws a script exception for a stale one, so a script that keeps a `Painter@` cannot crash the host |
| `RfNode`, `RfOwner` (u64 handles) | value types `Node`, `Owner` with `uint64 id`, `==` and `isNull()` |
| `rfSetProperty(ctx, node, atom, &value)` | `ctx.setProperty(node, atom, value)`, and `ctx.setProperty(node, "text", value)`: every `RfAtom` parameter of a Context method also takes a string |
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
`rfGetNodeUserData`, `rfGetProcAddress`): scripts keep their own maps. A test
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
   creates an owner per plugin, sets it current around each call into the
   plugin, catches script errors in its callback trampolines and calls
   `rfWidgetFail` or `rfReportDiagnostic`.

## The AngelScript host

`examples/angelscript/host.cpp` is about 650 lines of C++ (half of it the test). It:

- embeds AngelScript with the `string`, `array`, math and `throw` add-ons,
  registers the generated API, and gives scripts `Context@ ui` and `print`;
- builds a shell with a box `host-main` for the scripts' UI. `rfEnableWidgets`
  gives it the same look as the Rust apps (the default skin, its theme
  colors, the dock's tabs and drag preview); a script picks another skin
  with `ui.setSkin(RF_SKIN_HARBOR)` and the light side with
  `ui.setSkinScheme(RF_SKIN_SCHEME_LIGHT)`. Scripts style their own UI with
  the theme variables (`var(--panel)`, `var(--accent)`, ...), as
  `modeler.as` does;
- loads each script file as a **plugin**: an owner (`rfCreateOwner`), a
  module, then the script's `void load()` with the owner current;
- gives every action (`rfNextAction`) to every plugin's
  `void onAction(const Action &in)`;
- aborts a script call that runs longer than 2 seconds (a line callback);
- turns compiler errors and script exceptions into diagnostics
  (`rfReportDiagnostic`) with the file and the line.

Build and run it (Linux):

```sh
scripts/build_angelscript_example.sh            # C library, AngelScript, the host; then the test
out/angelscript/rf_as_host --window examples/angelscript/scripts/hello.as
out/angelscript/rf_as_host --window examples/angelscript/scripts/modeler.as examples/angelscript/scripts/plugin.as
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
| `widget.as` | a native widget class (`class Meter : NativeWidget`) with `measure`, `paint`, `event` and `access`, registered with `ui.registerWidget(info, "Meter")`; it throws when its `fail` property is set |
| `plugin.as` | an editor plugin: a dock panel (a new area under the editor's properties, so it adds to the editor and hides nothing), a menu item and a property grid for a type the script defines; unloading removes all of it |
| `modeler.as` | the start of a modeler: a dock with an outliner (tree-view), a 3D viewport (a render target with a scene: one cube mesh drawn per object, the selection outlined) and a property panel; selecting in the outliner shows the object, edits in the panel change the scene |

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
ui.registerWidget(info, "Meter");
```

The methods are the callback fields of `RfNativeWidgetInfo` and
`RfNativeWidgetInspectInfo` by name (`measure`, `paint`, `event`, `cursor`,
`propsChanged`, `access`, `layout`, `inspect`, `setRegion`); `as.predefined`
lists their exact signatures under `interface NativeWidget`. Each one is
optional: a missing method is a NULL callback, so only a class with
`layout` places its children itself. `void create(Widget@)` runs once for
each new node. The glue makes one object of the class per node and releases
it with the node.

A widget method that keeps its `Painter@` (or `Widget@`) and uses it after
the callback gets a script exception, not a crash (the test checks it).
A script exception in a widget method calls `rfWidgetFail`: that node gets
no more callbacks (it draws nothing) and a diagnostic names the owner, the
node, the type, the callback and the script line. Registering the type
again (a hot reload) brings it back.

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

## The headless test

`out/angelscript/rf_as_host --test examples/angelscript/scripts` runs the
scripts without a window (render targets stand in for the screen, so script
widgets paint) and checks: the counter counts; an edited `hello.as` reloads
with the count kept and the same button node; a script error and a build
error become diagnostics while the host goes on; a forced exception in a
widget's `paint` becomes a diagnostic and stops that widget only; fixing the
script brings it back with its state; the plugin's panel and menu item are
docked, kept over a reload, removed on unload and back on load.

`cargo test -p rf-gen` runs it (`tests/angelscript_host.rs`) when a C++
compiler, `third_party/angelscript` and a current
`target/release/librenderfi_c.a` are there; else it prints `skipped:` with
what is missing. It never downloads anything and never runs cargo.

## Limits and next steps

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
