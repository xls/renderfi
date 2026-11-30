# A renderfi app through a binding

All bindings sit on one C library, `rf-capi`. The API is described by `spec/renderfi.rfspec`, and `rf-gen` writes every binding from it. The long text is [c-and-bindings.md](../../../docs/guide/c-and-bindings.md).

| language | what you use | example | build and run |
|---|---|---|---|
| C | `include/renderfi/renderfi.h` | `examples/c/hello.c` (a PNG), `examples/c/window.c` (a window) | `scripts/build_c_example.sh`, `scripts/build_c_example.sh window` |
| C++ | `include/renderfi/renderfi.hpp` (C++17, RAII classes) | `examples/cpp/hello.cpp`, `examples/cpp/window.cpp` | `scripts/build_cpp_example.sh` |
| Python | `bindings/python/renderfi.py` (ctypes, with objects) | `examples/python/hello.py`, `examples/python/window.py` | `python3 examples/python/hello.py` after the C library is built |
| Swift | `examples/swift/Sources/RenderFi/RenderFi.swift` | `examples/swift/Sources/Demo/main.swift` | `scripts/build_swift_example.sh` |
| AngelScript (scripts in a host) | `bindings/angelscript/renderfi_as.h` | `examples/angelscript/host.cpp` | `scripts/build_angelscript_example.sh` (see the skill `add-script-language`) |

## Find a function: the objects

C is flat (`rfSetStylesheet`). The other bindings sort the API into objects, as a browser does (`document`, `Element`, `localStorage`). Look in the object first:

| you want | object | example (C++; Python is snake_case) |
|---|---|---|
| load markup, find nodes, run frames, input, actions, timers | the context `ui` (like `document`) | `ui.loadMarkup(text)`, `ui.querySelector("#save")`, `ui.update(w, h)`, `ui.nextAction()` |
| one node: properties, style, layout, children, text, focus | `Node` (like `Element`) | `node.set("text", rf::value("Hi"))`, `node.layout()`, `node.appendChild(child)` |
| a part of a widget node | `node.tree`, `node.dataGrid`, `node.dock`, `node.codeEditor`, `node.scroll` | `node.tree().addItem(...)` (C++), `node.tree.add_item(...)` (Python) |
| stylesheets, skins, dark and light | `ui.styles` | `ui.styles.set("app", css)` |
| signals (the data the markup shows) | `ui.data` | `ui.data.write(...)`; Python: `ui.data.set_list(...)` |
| files, images, SVGs, components | `ui.assets` | `ui.assets.setDirectory("assets")` |
| fetch, sockets, local storage, the router | `ui.net`, `ui.storage`, `ui.router` | `ui.storage.setItem(key, value)` |
| types, plugins, script hosts | `ui.engine.types`, `ui.engine.plugins`, `ui.engine.scripts` | `ui.engine.plugins.reload(name)` |
| the inspector, dumps, checks | `ui.tools` | `ui.tools.install()`, `ui.tools.dumpTree()` |
| the app and its windows | `App`, `Window` | `app.createWindow(info)`, `window.setTitle(...)` |

The full table is in [c-and-bindings.md](../../../docs/guide/c-and-bindings.md#objects); `docs/api.json` has the `group` and the `method` of every function.

## Build the C library

```sh
sh scripts/bootstrap.sh
cargo build --release -p rf-capi --features cpu-renderer     # target/release/librenderfi_c.a and librenderfi_c.so
```

On Windows the files are `renderfi_c.lib` and `renderfi_c.dll`. A smaller library leaves parts out with Cargo features: see [slim-builds.md](../../../docs/guide/slim-builds.md).

## The order of an app

1. `rfCreateApp`: connect to the window system.
2. `rfCreateContext`, then `rfEnableWidgets`, then `rfLoadMarkup` and `rfSetRoot`.
3. `rfCreateWindow` for the context.
4. `rfRun` with a frame callback. In the callback read the actions with `rfNextAction` and change the UI.
5. Destroy the window, the context and the app, in this order.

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

The same app in the other languages: the region `cpp-window` of `examples/cpp/window.cpp`, the region `py-window` of `examples/python/window.py`, and `examples/swift/Sources/Demo/main.swift`.

## Rules of the C API

- Every call returns an `RfResult`. A negative one is an error, and `rfGetLastError` has a text that says what to fix.
- A struct that you fill has `sType` set. The C++, Python and Swift bindings set it for you, and they fill the length of every string.
- Strings are a pointer and a length. They are UTF-8 and need no NUL at the end.
- A node is a 64-bit id. An old id gives an error and never a crash.
- Properties are generic: `rfSetProperty` with an atom, not one function per property.
- The UI never calls your code, with two exceptions: native widget callbacks and the destroy callback.
- A function says in the spec which thread may call it (`thread=free`, `any`, `owner`).

## Check your code like the guide does

`scripts/check_guide.sh` builds and runs `examples/c/guide.c`, `examples/cpp/guide.cpp` and the Python examples. Use `RF_AUTOCLOSE_MS=2000` to close a window example by itself. An agent runs the headless examples only.
