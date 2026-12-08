# TypeScript and JavaScript: the QuickJS host

renderfi has no script language inside (see [scripting.md](scripting.md)).
The example host in `examples/quickjs` adds JavaScript and TypeScript from
outside, on QuickJS (quickjs-ng). It is built like the AngelScript host:
a binding that rf-gen writes from the spec, a host program, script files as
plugins, and the script host of `<script>` sections in markup.

The purpose: an agent that ports a React or TypeScript web app can keep its
logic in TypeScript and move it over with few changes. The markup and the
CSS become renderfi markup and CSS; the handlers, the state and the fetch
calls stay TypeScript.

## The split: logic in JavaScript, frames native

The rule that keeps the app fast:

- **JavaScript runs the logic.** A handler reads the action, changes state
  (signals or properties), starts requests, and returns.
- **Everything of a frame stays native.** Style, layout, text, drawing and
  animation run in renderfi, in Rust, at the next update. No script runs
  in a frame, except the callbacks of a native widget written in script
  (`paint`, `measure`, `event`), and the host never runs a Promise job
  inside the library.

So a script writes `count.value = count.value + 1`, and the markup that reads
`{cart.count}` follows at the next update. A script never sets a text or a
class in a loop each frame, and never animates by hand: CSS transitions and
motion values do that natively.

What it costs, on one machine (Linux, x86-64, a release build; run them
yourself, the numbers change with the machine):

| work | QuickJS 0.18 (JavaScript) | AngelScript 2.39 | Rust |
|---|---|---|---|
| a call of an empty script function from C | 0.02 µs | 0.08 µs | (none) |
| a handler that writes 1 000 signals by path (`ui.data.set`) | 0.22 ms | 0.31 ms | 0.09 ms |
| the same with 1 000 signal handles (`signal.value = i`) | 0.14 ms | 0.14 ms | 0.006 ms |
| the same 1 000 writes from C through the C API (the floor of a binding) | 0.12 ms | | |
| 1 000 texts read the signals: the update after the handler (native) | 1.7 ms | | 1.7 ms |
| a loop of 10 000 000 steps of integer arithmetic | 250 ms | 110 ms | 24 ms |

```sh
scripts/build_quickjs_example.sh --bench              # the QuickJS column
scripts/build_angelscript_example.sh --no-test        # then: out/angelscript/rf_as_host --bench
cargo run --release -p renderfi --example script_cost # the Rust column
```

What the numbers say:

- A handler that changes 1 000 signals costs 0.2 ms in JavaScript, about
  twice the cost of the same writes from C or Rust: most of the time is the
  C API (the path lookup and the store), not the script. That is far below a
  frame (16.7 ms), so logic in TypeScript is fine for the handlers of an app.
- The update that follows (styles and layout of the 1 000 texts that read
  the signals) is the same 1.7 ms from JavaScript and from Rust: it is
  native in both.
- QuickJS is an interpreter. Pure computation (parsing a large file,
  sorting 100 000 rows, a physics step) is many times slower than in Rust.
  In the loop above QuickJS is about 10 times slower than Rust and 2 times
  slower than AngelScript. Port such code to Rust (a plugin, or the app),
  and keep the TypeScript for the logic around it. The port-web-app skill
  says when to do which.

## What not to port to the interpreter

Handlers in TypeScript are cheap: one runs once per event, and its writes cost a fraction of a millisecond (the table above). A React render model is not cheap. React runs a component's function again on each change of its state, builds a new tree of elements, and compares it with the last one. In QuickJS that is an interpreter building and comparing trees of objects on every change: on each key in a field, on each row that comes in, while a list scrolls. Pure computation in QuickJS is about ten times slower than in Rust (the loop in the table), and the objects it makes are work for its garbage collector.

renderfi does that part natively. The markup is the tree, the signals say what changed, and only the nodes that read a changed signal are styled and laid out again. So:

- **Do not run React, Preact or another virtual DOM in the host** to keep the components as they are. Port the JSX to markup and the state to signals ([port-web-app](../../.claude/skills/port-web-app/SKILL.md)); `rf-port rfml` does most of the markup ([Port a web app again when it changes](howto-port-by-diff.md)).
- **Keep lists native.** A list is a `<repeat>` over a list signal. A script changes the rows that changed (adds, removes, writes a field of a row), and does not build the list again on each change. A long list is a virtual `<repeat>` ([virtual-lists.md](virtual-lists.md)).
- **Keep derived values native.** What a component computed on each render (`useMemo`, a filter, a count) is an expression in the markup or a computed signal, not script that runs on each change.
- **Keep per-frame work native.** No script per frame: no animation by hand, no scroll handler that sets styles, no timer at 60 Hz. CSS transitions and animations, motion values and native widgets do that.

What stays TypeScript: the event handlers, reducers, validation, routing decisions, and the fetch calls with their JSON-to-signals code.

## Build and run

```sh
scripts/bootstrap_quickjs.sh                      # QuickJS, pinned in third_party/quickjs.lock
scripts/build_quickjs_example.sh                  # the C library, QuickJS, the host; then the headless test
```

On Windows: `scripts\build_quickjs_example.cmd` (or the `.ps1` file).
The host is `out/quickjs/rf_qjs_host`:

| command | what it does |
|---|---|
| `rf_qjs_host --window a.ts b.js` | a window; each file is a plugin; edit a file while it runs |
| `rf_qjs_host --window --live examples/quickjs/live/counter.rfml` | a component's script in a code editor next to the running component, applied as you type ([Live editing](#live-editing)) |
| `rf_qjs_host --test examples/quickjs/scripts` | the headless test |
| `rf_qjs_host --bench` | the numbers above |
| `rf_qjs_host --language-server [a.ts ...]` | completion, hover and signature help for VS Code and other editors |
| `rf_qjs_host --compile-scripts ASSETS OUT` | the sections of an asset folder ahead of time (`rf-bundle pack --compile-scripts`) |
| `rf_qjs_host --write-dts examples/quickjs` | writes `host.d.ts` (the host's globals) |

QuickJS comes as the amalgamated sources of the quickjs-ng release (one C
file), checked by its SHA-256, under the MIT license. It is never in git.

## The binding

`cargo run -p rf-gen` writes `bindings/quickjs/renderfi_qjs.h`,
`renderfi_qjs.cpp` and `renderfi.d.ts`. The rules are at the top of
`crates/rf-gen/src/emit_quickjs.rs`. Every function of the spec is bound, or
left out by the same rules and list as the AngelScript binding (a test
checks it).

| C (spec) | JavaScript |
|---|---|
| the groups (`group=`) | objects: the global `ui` (the context) and its parts (`ui.styles.set(...)`, `ui.engine.plugins.load(...)`); the groups without a handle in the global `rf` (`rf.trace.begin(id)`) |
| `RfNode` | a `Node` object with the methods of `node` and its parts (`node.set("text", "Hi")`, `node.tree.addItem(...)`); `node.id` is the handle, `a.equals(b)` compares |
| other u64 handles (`RfOwner`, `RfFetch`) | numbers |
| `RfWidget`, `RfPainter`, the handles lent to a callback | objects that throw when they are used after their callback |
| strings, bytes out | strings, an `ArrayBuffer` |
| structs | plain objects; a field left out is zero; `sType` and `pNext` are set by the glue |
| `RfValue` | a plain value: a string, a number, a boolean, null, a Node |
| enums | strings: `"harbor"` for `RF_SKIN_HARBOR`; flags are numbers or arrays of names (`["noCookies"]`) |
| `RfAtom` | a string or the atom |
| outs | the return value; several outs: an object of them; `empty`: undefined when there was nothing |
| a negative `RfResult` | a thrown `Error` with the text of `rfGetLastError`; `error.code` is the result (`"errorParse"`) |
| callbacks | JS functions |
| `async=` functions | a second method `<name>Async` that returns a Promise (`ui.net.fetchAsync`, `ui.setTimerAsync`) |

`renderfi.d.ts` has every type, struct, enum and method with the docs of the
spec. Put it and `examples/quickjs/host.d.ts` in a `tsconfig.json`
(`examples/quickjs/tsconfig.json` does), with a `lib` without DOM: VS Code
then types `ui`, the nodes and every struct.

## Script files and sections

A script file is a plugin with its own owner, as in the AngelScript host.
Its top-level code runs when it loads. Then the host calls the functions it
has (all optional): `load()` after every load and reload, `unload()`, and
`onAction(action)` for every action.

A section of markup is an ES module of its own:

```html
<box style="flex-direction: column; gap: 8">
  <script type="text/typescript">
    let clicks: number = 0;
    function bump(self: rf.Node | null, action: rf.Action): void {
      clicks++;
      ui.getNodeById("clicks")?.set("text", "Clicks: " + clicks);
    }
  </script>
  <text id="clicks">Clicks: 0</text>
  <button on-click="bump"><text>Bump</text></button>
</box>
```

- The types are `text/typescript` (also `application/typescript`) and
  `text/javascript` (also `application/javascript` and `module`).
- An action calls the top-level function of its name with the component
  instance (`self`, null in a document) and the action. `ready(root)` runs
  when the tree of a document is built.
- Sections and files import each other with paths: `import { label } from
  "./lib/format.ts"`. The path is from the file of the section (in the asset
  folder). Packages (`import "react"`) are not supported.
- Errors are diagnostics with the line of the file: the line of a `.rfml`
  file for a section, of the `.ts` file for a file.

### Hot reload keeps the state

A new text (`rfReloadScript`, a changed file) is built first. When it does
not build, the old module runs on and the diagnostics say why. When it
builds, the new module runs its top-level code, gets the values of the
top-level `let` and `var` of the old module, and runs `load()`. A `const`
starts again. Keep the state that must live over a reload in `let`s, or in
signals (a signal handle keeps its value anyway). A changed imported file
gets a new module at the next reload of what imports it.

### Live editing

```sh
out/quickjs/rf_qjs_host --window --live examples/quickjs/live/counter.rfml
```

`examples/quickjs/live/counter.rfml` is a components file with one
component, `live-counter`. Its `<script type="text/typescript">` section
has the functions `inc` and `reset` for the buttons, and a widget class
`Gauge` that the script draws itself (`<live-gauge>` in the template). The
host shows two instances next to renderfi's code editor with the script.
It is the TypeScript twin of the AngelScript demo
(`rf_as_host --live examples/angelscript/live/counter.rfml`), and both hosts
use the same code for it: `examples/scripting/live_editor.h`.

- **Typing applies the text.** Each change of the editor starts a timer of
  250 ms again. After the pause the host calls `rfReloadScript` with the
  editor's text: the text is stripped, compiled and started like a hot
  reload. The counters keep their counts (they are in the props of the
  instances), and the top-level `let`s keep their values.
- **A text that does not build** shows in the editor: a squiggle under the
  line with the message of the stripper or of QuickJS, a red dot in the
  gutter, and the first problem below the preview. The old code keeps
  running.
- **An error while the script runs** points at its line the same way. An
  exception in `Gauge.paint` stops only that gauge: the other instance
  paints on, and the buttons of both still work. The next text that builds
  registers the type again and the gauge comes back.
- **Editor help.** The editor asks the host (`rfCodeEditorAttachScript`):
  completion after `.` and while you type, the doc beside the list and on
  hover, and signature help. The answers are the ones of
  [Editor help](#editor-help).
- When another program saves the `.rfml` file, the editor shows the new
  text. A change of the template alone does not reload the script.

## TypeScript by type stripping

The host runs TypeScript the way Node (22.6 and later), Deno, Bun and
esbuild do: it erases the types and runs the JavaScript that is left. It
does not check types (the editor and `tsc` do). The subset is the one of
the TypeScript option `erasableSyntaxOnly` (TypeScript 5.8 and later), so
`tsc --noEmit` with that option finds every construct the host refuses
before the host sees the file; `examples/quickjs/tsconfig.json` turns it on.
The one difference: the host also takes `enum`, which that option refuses.

The host also runs plain `.js` files. To use `tsc`, esbuild or swc instead
of the stripper, compile to JavaScript as a build step and load the output.

The stripper:
`examples/quickjs/tsparse.cpp` erases annotations, interfaces, type aliases,
`declare`, generics, `as` and `satisfies`, `!`, optional marks, access
modifiers, `implements`, overloads and imports of types. The erased text
becomes spaces, so every line and column of the JavaScript is the line and
column of the TypeScript: an error names the line of the `.ts` file, and no
source map is needed. An `enum` becomes an object on the same lines.

What TypeScript turns into code of its own is refused with its line:
parameter properties (`constructor(private x: number)`), namespaces with
values, decorators, `import x = require()`, `export =` and `<T>x` casts.
The test strips a corpus of tricky cases (`examples/quickjs/scripts/strip-corpus.ts`)
and runs it: every check in it holds in the JavaScript.

The compile stage strips and compiles a section to QuickJS bytecode on any
thread (a JS runtime of its own), so `<script defer>` and `<script async>`
build in the background, the cache keeps the bytecode, and
`--compile-scripts` builds a folder ahead of time.

## Native widgets in TypeScript

A class with the callbacks of `RfNativeWidgetInfo` as methods is a node type:

```typescript
// from: examples/quickjs/scripts/widget.ts#ts-widget
class Meter implements rf.NativeWidget {
    value = 3; // 0..10, the state of one meter
    paints = 0;

    // runs once for each new node
    create(w: rf.Widget): void {
        this.value = Number(w.getProperty("level"));
    }

    measure(w: rf.Widget, availableWidth: number, availableHeight: number) {
        return { width: 220, height: 36 };
    }

    paint(w: rf.Widget, p: rf.Painter): void {
        const s = w.getState();
        kept = p;
        this.paints++;
        totalPaints++;
        // the app sets fail="true" to show what a script error does: the
        // widget stops drawing and a diagnostic names this line
        if (w.getProperty("fail")) throw new Error("forced failure");
        p.rect({ x: 0, y: 0, width: s.width, height: s.height }, 6, 0xff1b1f24);
        const step = (s.width - 8) / 10;
        for (let i = 0; i < 10; i++) {
            p.rect({ x: 4 + i * step, y: 4, width: step - 3, height: s.height - 8 }, 3, i < this.value ? 0xff39c27a : 0xff2c333b);
        }
        p.border({ x: 0, y: 0, width: s.width, height: s.height }, 6, 1, s.focused ? 0xff7dffb0 : 0xff3a424c);
    }

    event(w: rf.Widget, e: rf.WidgetEvent): boolean {
        if (e.type === "wheel") {
            this.set(w, this.value + (e.dy < 0 ? 1 : -1));
            return true;
        }
        if (e.type === "pointerDown") {
            this.set(w, this.value + 1);
            return true;
        }
        return false;
    }

    access(w: rf.Widget, b: rf.AccessBuilder): void {
        const s = w.getState();
        b.begin(1, "meter", "Level", { x: 0, y: 0, width: s.width, height: s.height });
        b.setValue(String(this.value));
        b.end();
    }

    set(w: rf.Widget, v: number): void {
        this.value = Math.max(0, Math.min(10, v));
        w.emit("meter.changed", this.value);
        w.requestRepaint();
    }
}

export function load(): void {
    // the node type: a box with two properties of its own
    ui.engine.types.registerWidget(
        {
            name: "level-meter",
            base: "box",
            properties: [
                { name: "level", valueType: "int", flags: ["paint"], defaultValue: 3 },
                { name: "fail", valueType: "bool", flags: ["paint"], defaultValue: false },
            ],
        },
        Meter,
    );
```

## Signals

```typescript
// from: examples/quickjs/scripts/signals.ts#ts-signals
let saves = 0;

// typed handles: a signal that has a value keeps it (after a reload too)
const count = ui.data.signal<number>("cart.count", 0);
const note = ui.data.signal<string>("cart.note", "empty");

// the markup the panel was made from (carried over a reload)
let built = "";

const MARKUP = `
    <box id="cart" style="flex-direction: column; gap: 8; padding: 24; align-items: flex-start">
      <text id="cart-count">{cart.count} {plural(cart.count, "item", "items")}</text>
      <text id="cart-total">Total: {cart.total}</text>
      <text id="cart-note" class={cart.total > 20 ? "big" : "small"}>{cart.note}</text>
      <button id="cart-add" on-click="cart.add"><text>Add</text></button>
    </box>`;

export function load(): void {
    let panel = ui.getNodeById("cart");
    if (panel && built !== MARKUP) {
        panel.destroy();
        panel = undefined;
    }
    if (!panel) {
        panel = ui.loadMarkup(MARKUP);
        ui.getNodeById("host-main")!.appendChild(panel);
        built = MARKUP;
    }
    ui.data.set("cart.price", 7.5);
    // a value that follows from other values is a computed signal, not code
    ui.data.setComputed("cart.total", "cart.count * cart.price");
    // a watch: for work outside the UI (here: count the saves)
    ui.data.createWatch({ kind: "path", text: "cart.total" }, () => saves++);
}

export function onAction(a: rf.Action): void {
    if (a.name === "cart.add") {
        count.value = count.value + 1;
        note.value = count.value > 2 ? "full" : "some";
    }
}
```

## Async: Promises, timers, fetch

- The host runs the Promise jobs after each of its calls into script and
  once per frame, on the owner thread, never inside a callback of the
  library. `setTimeout`, `setInterval` and `queueMicrotask` work as on the
  web; a timer runs in a frame.
- `fetch(url, init)` returns a Promise of a `Response` (`status`, `ok`,
  `headers.get`, `text()`, `json()`, `arrayBuffer()`). It is written on
  `ui.net.fetch`.
- `AbortController` and `AbortSignal` are cancel groups of renderfi:
  `controller.abort()` is `ui.net.cancel(group)`, and the request ends with
  an `AbortError`. `AbortSignal.timeout(ms)` is a group with a time limit.
- `matchMedia(query)` and `window.matchMedia(query)` give a
  `MediaQueryList` (`matches`, `media`, `onchange`,
  `addEventListener("change", ...)`) on a media signal of renderfi
  (`ui.styles.setMediaSignal`): a listener runs once per change, and nothing
  runs while the size and the settings stay the same. A query that does not
  parse throws a `SyntaxError`. See
  [matchMedia and media signals](css.md#in-code-matchmedia-and-media-signals).

## Editor help

The host answers completion, hover and signature help
(`examples/quickjs/completion.cpp`). QuickJS keeps no types, so the answers
come from declarations: `renderfi.d.ts` (the bindings give its text), the
host's `host.d.ts`, and the file itself, read by the parser of the stripper
(its functions, classes, interfaces, variables and the parameters of the
function at the place). A chain such as `ui.getNodeById("a")!.tree.` is
followed member by member. In a widget class the missing callbacks complete
as skeletons, with "Implement missing members", and "New native widget"
puts in a class that registers and paints.

## Limits

- Pure computation is slow in QuickJS (see the table): port hot loops to Rust.
- No packages and no `node_modules`: imports are paths of script files.
- No JSX in the stripper: write markup in `.rfml` files or strings.
- No type checking in the host: run `tsc --noEmit` (with `erasableSyntaxOnly`) in the editor or in CI.
- The completion follows declared types; it does not infer the types of
  generics or of callbacks' parameters.
- `fetch` reads the whole body (no streams); `Response.headers` has `get` and
  `has` only.
- The checklist of native widgets (`rfCheckNativeWidgets`) is not run on
  script widgets yet (the AngelScript host does it).
- The network part of the test needs POSIX sockets (it is skipped on Windows).
