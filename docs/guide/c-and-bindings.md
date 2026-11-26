# C, C++, Python and the binding rules

renderfi has a stable C ABI in the style of Vulkan: `sType`/`pNext` structs, create infos, handles, result codes and versioning.
The header, the Rust FFI types, the C++ wrapper, the Python module and the JSON schema are all **generated** from one file, `spec/renderfi.rfspec`.
Nothing is written by hand twice, so a language binding cannot drift from the library.

| file | what |
|---|---|
| `spec/renderfi.rfspec` | the single source of truth: types, functions, thread rules, built-in node types and properties |
| `include/renderfi/renderfi.h` | the C header |
| `include/renderfi/renderfi.hpp` | a C++17 header-only wrapper |
| `bindings/python/renderfi.py` | a `ctypes` module with the exact C signatures |
| `docs/api.json` | the schema as data, for tools and AI. The library serves the same text: `rfGetSchemaJson` |
| `crates/rf-capi` | the library (`librenderfi_c.a`, `librenderfi_c.so`). Signatures are checked against the spec at compile time |

Rebuild everything after a spec change with `cargo run -p rf-gen`. `cargo run -p rf-gen -- --check` fails if a generated file is stale.

Build the library: `cargo build --release -p rf-capi`. The scripts `scripts/build_c_example.sh`, `scripts/build_cpp_example.sh` and `scripts/check_guide.sh` build and run the examples.

## What the C API can do

The C API is the same engine through a generic interface. It is for apps in other languages, for tools, and for embedding.

| group | functions |
|---|---|
| context | `rfCreateContext`, `rfDestroyContext`, `rfGetApiVersion`, `rfGetSchemaJson` |
| names | `rfIntern`, `rfGetAtomName` (atoms are interned strings: types and properties are named by atoms) |
| reflection | `rfEnumerateTypes`, `rfFindType`, `rfGetTypeInfo`, `rfGetPropertyInfo` |
| tree | `rfCreateNode`, `rfDestroyNode`, `rfAppendChild`, `rfInsertChild`, `rfDetachNode`, `rfSetRoot` |
| properties | `rfSetProperty` (a null-typed value resets it), `rfGetProperty` |
| markup and style | `rfLoadMarkup`, `rfSetStylesheet`, `rfSetLanguageText`, `rfAddSvg` |
| files ([assets](assets.md#c-and-c)) | `rfSetAssetBundle` (an archive from `rf-bundle pack`, also as a C array), `rfSetAssetDirectory`, `rfLoadMarkupFile`, `rfSetStylesheetFile`, `rfLoadLanguageFile`, `rfAssetsPending`; `RF_ACTION_LOAD` / `RF_ACTION_ERROR` actions |
| data | `rfSetData`, `rfSetList`, `rfBind` |
| property schemas | `rfSetPropertySchema`: describe an app object (an array of `RfPropertyField`) for `<property-grid schema="name"/>` |
| pictures | `rfSetImage`, `rfLoadImage` (PNG, JPEG, BMP, ICO, TGA, QOI, PSD, HDR, DDS), `rfSetDrawing` |
| render targets | `rfCreateTarget`, `rfResizeTarget`, `rfDestroyTarget`, `rfRenderNodeToTarget` |
| your own types | `rfRegisterType` (a widget type for markup, with new properties and defaults) |
| frames | `rfUpdate`, `rfGetLayout`, `rfRenderToPng` |
| input | `rfInput`, `rfNextAction`, `rfFocus`, `rfGetImeArea`, `rfAcceptDrop` |
| debugging | `rfDumpTree`, `rfDumpAccessibility`, `rfSetDebugOverlay`, `rfGetLastError` |
| threads | `rfBeginTransaction`, `rfCommitTransaction` |

What it does **not** have yet:

- The widgets and docking (`select`, `slider`, `dock`...) are Rust crates. They are not registered in a C context. You can register **your own** widget types with `rfRegisterType`.
- A window and a GPU renderer. From C you render to a PNG, or you take over drawing in your host. A native window comes from the host app.
- A way to find a node by `id`. Markup gives you only the root handle. Keep the handles of nodes you create with `rfCreateNode`, or use `RfAction.node` and `RfAction.target`, which name the nodes that were hit.
- Classes have no function of their own: `rfSetProperty(ctx, node, atom("class"), "a b")`.

Everything else is generic. Any node type and property in [markup](markup.md) and [CSS](css.md) works from C.

## Rules of the API

Every function says which thread may call it:

| `thread=` | meaning |
|---|---|
| `free` | any thread, any time, never queued |
| `any` | any thread. Off the owner thread the call is queued and applied at the next `rfUpdate`, in order. The result is `RF_QUEUED` |
| `owner` | only the thread that created the context. Another thread gets `RF_ERROR_WRONG_THREAD` |

`rfBeginTransaction` and `rfCommitTransaction` group a thread's changes. They apply together, so no frame shows half a panel. A node handle is valid at once, even if its creation is queued.

Result codes: `RF_SUCCESS` 0, `RF_INCOMPLETE` 1, `RF_QUEUED` 2, `RF_EMPTY` 3 (no more actions) are not errors. Negative values are errors:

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

**Input and actions.** `rfInput` takes an `RfInputEvent` (`type`, `x`, `y`, `dx`, `dy`, `button`, `key`, `character`, `modifiers`, `text`, `data`). Call `rfUpdate` first, so there is a layout to hit.
Drags from other apps are input too: `RF_INPUT_DROP_ENTER` (`text`: the offered MIME types, one per line), `RF_INPUT_DROP_MOVE`, `RF_INPUT_DROP_LEAVE` and `RF_INPUT_DROP` (`text`: the MIME type, `data` + `dataLength`: the bytes). After each enter and move, `rfAcceptDrop` gives the MIME type the node under the pointer takes: accept the window's drag in it, or refuse on `RF_EMPTY`. `RF_INPUT_POINTER_CANCEL` tells the UI that the system took the pointer (a drag out of the window started).
Actions come out of `rfNextAction` one by one (`RF_EMPTY` when done) as `RfAction`: `event`, `name` + `nameLength`, `node`, `target`, `x`, `y`, `dx`, `dy`, `button`, `key`, `character`, `modifiers`, `payload` (what a native widget sent, or for `RF_ACTION_DROP` the file paths, the text or a dropped image's name). See [the actions model](markup.md#events-and-actions).

**Lifetimes of returned pointers.**

| pointer | valid until |
|---|---|
| `RfAction.name` | the next `rfInput` or `rfUpdate` |
| the MIME type from `rfAcceptDrop` | the next `rfAcceptDrop` call |
| text from `rfDumpTree` and `rfDumpAccessibility` | the next dump call |
| text from `rfGetLastError` | the next failing call |
| `rfGetAtomName`, `RfTypeInfo.doc`, `RfPropertyInfo.doc`, `rfGetSchemaJson` | the context (or process) lifetime |
| `rfGetProperty` string data | the node changes |

**Versioning** follows Vulkan: `RF_MAKE_API_VERSION(major, minor, patch)`. A context accepts callers written for the same major version and an older or equal minor version.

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
```

```c
// from: examples/c/guide.c#c-setup
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>"
    "  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>"
    "  <text text={title}>Title</text>"
    "  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>"
    "  <canvas src='plot' style='height: 60; background-color: #111317'/>"
    "</box>";

/* Load markup, style it, fill its data, and add a button made in code. */
static int setup(RfContext ctx, RfNode* root, RfNode* button) {
    CHECK(rfLoadMarkup(ctx, MARKUP, strlen(MARKUP), root)); /* RF_ERROR_PARSE: read the text with rfGetLastError */
    CHECK(rfSetRoot(ctx, *root));

    const char* css = ".btn:hover { background-color: #454953 }";
    CHECK(rfSetStylesheet(ctx, "theme", 5, css, strlen(css))); /* same name again: replace it */

    RfValue title = string_value("Hello from C");
    CHECK(rfSetData(ctx, "title", 5, &title));
    RfField f1[1] = { { "name", 4, string_value("main.c") } };
    RfField f2[1] = { { "name", 4, string_value("renderfi.h") } };
    RfRow rows[2] = { { "a", 1, f1, 1 }, { "b", 1, f2, 1 } };
    CHECK(rfSetList(ctx, "files", 5, rows, 2));

    /* markup gives no handles to its nodes: keep the handles of nodes you make yourself */
    CHECK(rfCreateNode(ctx, atom(ctx, "box"), button));
    CHECK(set(ctx, *button, "class", "btn"));
    CHECK(set(ctx, *button, "on-click", "go"));
    RfNode label;
    CHECK(rfCreateNode(ctx, atom(ctx, "text"), &label));
    CHECK(set(ctx, label, "text", "Go"));
    CHECK(rfAppendChild(ctx, *button, label));
    CHECK(rfAppendChild(ctx, *root, *button));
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
    e.x = r.x + r.width / 2; e.y = r.y + r.height / 2;
    e.type = RF_INPUT_POINTER_MOVE; CHECK(rfInput(ctx, &e));
    e.type = RF_INPUT_POINTER_DOWN; e.button = 0; CHECK(rfInput(ctx, &e));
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
    CHECK(rfCreateNode(ctx, atom(ctx, "box"), &zone));
    CHECK(set(ctx, zone, "on-drop", "open.files"));
    CHECK(set(ctx, zone, "drop-accept", "files"));
    CHECK(set(ctx, zone, "height", "40"));
    CHECK(rfAppendChild(ctx, root, zone));
    RfRect r;
    CHECK(rfUpdate(ctx, 480, 300));
    CHECK(rfGetLayout(ctx, zone, &r));

    RfInputEvent e; memset(&e, 0, sizeof e);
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
    RfNode text;
    rfBeginTransaction(job->ctx);
    rfCreateNode(job->ctx, atom(job->ctx, "text"), &text); /* the handle is valid at once */
    set(job->ctx, text, "text", "added from a worker thread");
    rfAppendChild(job->ctx, job->parent, text);
    RfResult r = rfCommitTransaction(job->ctx); /* RF_QUEUED: not applied yet */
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

## C++

`renderfi.hpp` is generated by rules, so it is always complete:

- `rf::Context` owns the `RfContext` (made in the constructor, destroyed in the destructor, movable, not copyable).
- Every function whose first parameter is the context becomes a method: `rfSetStylesheet(ctx, ...)` is `ui.setStylesheet(...)`.
- `const char* x` + `size_t xLength` become one `std::string_view`.
- A pointer + length pair that is returned becomes a returned `std::string_view`.
- The two-call array idiom becomes a returned `std::vector`.
- A single out pointer becomes the return value.
- A negative `RfResult` throws `rf::Error` (with `code` and the message of `rfGetLastError`).
- `rf::value(...)` makes an `RfValue` from a `std::string_view`, a `double` or a `bool`. `ui.atom("name")` interns a name.
- `ui.nextAction()` leaves the struct empty (`name == nullptr`) when there are no more actions: `RF_EMPTY` is not an error, so it does not throw.

```cpp
// from: examples/cpp/guide.cpp#cpp-setup
// rf::Context owns the RfContext. Methods are the C functions without the "rf"
// prefix and the context argument. A negative RfResult throws rf::Error.
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>"
    "  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>"
    "  <text text={title}>Title</text>"
    "  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>"
    "  <canvas src='plot' style='height: 60; background-color: #111317'/>"
    "</box>";

// rf::value makes an RfValue. A string value points at your bytes: keep them alive during the call.
static void setup(rf::Context& ui, RfNode& root, RfNode& button) {
    root = ui.loadMarkup(MARKUP);  // throws rf::Error with the parse problems
    ui.setRoot(root);
    ui.setStylesheet("theme", ".btn:hover { background-color: #454953 }");

    RfValue title = rf::value(std::string_view("Hello from C++"));
    ui.setData("title", &title);
    RfField f1[1] = {{"name", 4, rf::value(std::string_view("main.cpp"))}};
    RfField f2[1] = {{"name", 4, rf::value(std::string_view("renderfi.hpp"))}};
    RfRow rows[2] = {{"a", 1, f1, 1}, {"b", 1, f2, 1}};
    ui.setList("files", rows, 2);

    // markup gives no handles to its nodes: keep the handles of nodes you make yourself
    auto set = [&](RfNode node, const char* prop, std::string_view text) {
        RfValue v = rf::value(text);
        ui.setProperty(node, ui.atom(prop), &v);
    };
    button = ui.createNode(ui.atom("box"));
    set(button, "class", "btn");
    set(button, "on-click", "go");
    RfNode label = ui.createNode(ui.atom("text"));
    set(label, "text", "Go");
    ui.appendChild(button, label);
    ui.appendChild(root, button);
}
```

```cpp
// from: examples/cpp/guide.cpp#cpp-input
// Click a node like a user, then read the actions it caused.
static int click(rf::Context& ui, RfNode node, std::string_view expect) {
    ui.update(480, 300);  // input needs a layout
    RfRect r = ui.getLayout(node);  // out parameters became return values
    RfInputEvent e{};
    e.x = r.x + r.width / 2;
    e.y = r.y + r.height / 2;
    e.type = RF_INPUT_POINTER_MOVE; ui.input(&e);
    e.type = RF_INPUT_POINTER_DOWN; e.button = 0; ui.input(&e);
    e.type = RF_INPUT_POINTER_UP; ui.input(&e);

    int found = 0;
    for (;;) {
        RfAction a = ui.nextAction();
        if (!a.name) break;  // the queue is empty (RF_EMPTY leaves the struct as it was)
        std::string_view name(a.name, a.nameLength);  // valid until the next input or update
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
// from: examples/cpp/guide.cpp#cpp-thread
// Another thread may call the functions marked `any` in the spec. Its changes are
// queued, and applied together at the next update() on the owner thread.
static void add_from_thread(rf::Context& ui, RfNode parent) {
    std::thread([&ui, parent] {
        ui.beginTransaction();
        RfNode text = ui.createNode(ui.atom("text"));
        RfValue v = rf::value(std::string_view("added from a worker thread"));
        ui.setProperty(text, ui.atom("text"), &v);
        ui.appendChild(parent, text);
        ui.commitTransaction();  // RF_QUEUED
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

Build and run: `scripts/build_cpp_example.sh` for `examples/cpp/hello.cpp`, or `scripts/check_guide.sh` for the code above.

## Python

`bindings/python/renderfi.py` is a `ctypes` module. `rf.load(path)` loads `librenderfi_c.so` and gives every function its argument and result types. All structs and enums are there with their C names. Helpers: `rf.utf8(text) -> (pointer, length)`, `rf.atom(lib, ctx, name)`, `rf.string_value(text)`, `rf.last_error(lib, ctx)`.

- Strings are UTF-8 pointer + length. Keep the Python `bytes` alive while the pointer is used (the code below keeps them in a list).
- Check every result: a negative number is an error.
- A widget drawn and driven by Python: `rf.NativeWidget` and `rf.register_native_widget`, see [native-widgets.md](native-widgets.md#python).

```python
# from: examples/python/guide.py#py-helpers
import renderfi as rf

lib = rf.load(os.path.join(root_dir, "target", "release", "librenderfi_c.so"))  # every function has its types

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
    p, n = rf.utf8(name)
    keep.append(p)
    return rf.RfField(ctypes.cast(p, ctypes.POINTER(ctypes.c_char)), n, value(text))

def set_property(ctx, node, prop, text):
    check(lib.rfSetProperty(ctx, node, rf.atom(lib, ctx, prop), ctypes.byref(value(text))))
```

```python
# from: examples/python/guide.py#py-setup
MARKUP = """
<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>
  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>
  <text text={title}>Title</text>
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

    path = rf.utf8("title")
    check(lib.rfSetData(ctx, path[0], path[1], ctypes.byref(value("Hello from Python"))))
    fields = (rf.RfField * 2)(field("name", "main.py"), field("name", "renderfi.py"))
    rows = (rf.RfRow * 2)()
    for i, key in enumerate([b"a", b"b"]):
        keep.append(key)
        rows[i] = rf.RfRow(ctypes.cast(ctypes.c_char_p(key), ctypes.POINTER(ctypes.c_char)), 1, ctypes.pointer(fields[i]), 1)
    files = rf.utf8("files")
    check(lib.rfSetList(ctx, files[0], files[1], rows, 2))

    # markup gives no handles to its nodes: keep the handles of nodes you make yourself
    button, label = rf.RfNode(), rf.RfNode()
    check(lib.rfCreateNode(ctx, rf.atom(lib, ctx, "box"), ctypes.byref(button)))
    set_property(ctx, button, "class", "btn")
    set_property(ctx, button, "on-click", "go")
    check(lib.rfCreateNode(ctx, rf.atom(lib, ctx, "text"), ctypes.byref(label)))
    set_property(ctx, label, "text", "Go")
    check(lib.rfAppendChild(ctx, button, label))
    check(lib.rfAppendChild(ctx, root, button))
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

```python
# from: examples/python/guide.py#py-thread
def add_from_thread(ctx, parent):
    """Another thread may call the functions marked `any` in the spec. Its changes are
    queued, and applied together at the next rfUpdate on the owner thread."""
    def work():
        text = rf.RfNode()
        check(lib.rfBeginTransaction(ctx))
        check(lib.rfCreateNode(ctx, rf.atom(lib, ctx, "text"), ctypes.byref(text)))
        set_property(ctx, text, "text", "added from a worker thread")
        check(lib.rfAppendChild(ctx, parent, text))
        assert lib.rfCommitTransaction(ctx) == rf.RF_QUEUED
    t = threading.Thread(target=work)
    t.start()
    t.join()
```

Run: `cargo build --release -p rf-capi && python3 examples/python/guide.py`.

## Binding rules

The generator (`rf-gen`) enforces these rules, so that **every** language can bind the API:

- No unions, no varargs, no bitfields, no structs passed by value.
- Fixed-width integers. Enums are `int32_t`. Flags are `uint32_t` (Vulkan style: a `FlagBits` enum plus a `Flags` typedef).
- Strings are UTF-8 pointer plus length, never NUL-terminated by contract.
- Every parameter is marked in, out or inout, and optional where it can be null. Arrays say which parameter holds their length (`len=`). Returned pointers have a documented lifetime.
- Extensible structs start with `sType` and `pNext`.
- Errors are only result codes. Panics are caught at the boundary and become `RF_ERROR_INTERNAL`.
- Handles: contexts are opaque pointers. Nodes are 64-bit generational ids: safe to store in any language, and a destroyed node's handle stays invalid forever.
- No callbacks. Input goes in, actions come out. This keeps garbage-collected languages simple: there are no lifetimes to manage across the boundary.
- Properties are generic (`rfSetProperty` with an atom), not one function per property. New widgets and properties are new reflection entries, so the ABI barely changes between versions.

**Binding another language.** Three ways, from least to most work:

1. Load `docs/api.json` (or call `rfGetSchemaJson`) at run time. It lists every function with parameters, directions and thread rules, every struct, enum and built-in type with all properties. A dynamic language can generate its calls from it.
2. Use the C header with the language's FFI.
3. Add an emitter to `crates/rf-gen` (see `emit_python.rs`, about 100 lines, for an example). The spec is the input, so the new binding is complete from the first run.

At run time, any language can discover the node types and properties: `rfEnumerateTypes`, `rfGetTypeInfo`, `rfGetPropertyInfo` (base-type properties first). This is how tools, inspectors and AI find out what exists.
