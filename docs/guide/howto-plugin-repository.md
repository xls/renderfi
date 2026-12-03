# How to ship a widget as a plugin from its own repository

**Goal**: a widget type (and functions for bindings and scripts) in a crate of its own, that any renderfi app uses linked in (static) or loads from a folder at run time (dynamic, with hot reload), in C, C++, Rust, Python or a script language.

Start from `templates/plugin`. It is a crate on `rf-plugin`, outside the renderfi workspace, with its own `Cargo.lock`. Its [README](../../templates/plugin/README.md) lists the files. The reference is [plugins.md](plugins.md); the examples there (`examples/plugins`) are the same pattern inside the workspace.

A widget for Rust apps only can also be a plain crate with a `register(ui)` function, like `src/dial.rs` of the app template. Make it a plugin when apps in other languages, script hosts or the language server must see it, or when it must load at run time.

## Steps

### 1. Copy the template

Copy `templates/plugin` to a new repository. Give the package its name, and use the `git` line for `rf-plugin`. Choose the plugin's name (a C identifier) and write it in three places: `name` in `tags.rfplugin`, `name:` in `rf_plugin::plugin!`, and the `api` line of `tags.rfspec`.

### 2. One crate, three builds

```toml
[lib]
crate-type = ["rlib", "cdylib", "staticlib"]
```

`rlib` is for Rust apps that link it in, `staticlib` for C and C++ apps that link it in, `cdylib` for a plugin folder. The plugin calls renderfi only through `rf_plugin::api()`, so the library links no renderfi code.

### 3. The entry and the widget

The entry registers what the plugin adds. All of it belongs to the plugin's owner, so unloading the plugin takes it away.

```rust
// from: templates/plugin/src/lib.rs#plugin
use rf_plugin::abi::*;
use rf_plugin::{Plugin, check, text};

/// The calls with values and the registration of the functions of
/// tags.rfspec (written by rf-gen: do not edit).
mod functions;

/// The entry: what the plugin adds to a context. All of it belongs to the
/// plugin's owner: unloading the plugin takes it away again.
fn install(p: &Plugin) -> Result<(), RfResult> {
    register_chip(p)?;
    check(functions::register_functions(p.api, p.context))?;
    Ok(())
}

rf_plugin::plugin! { name: tags, version: "0.1.0", widgets: "tag-chip", providers: "", install: install }
```

A widget type here is a node type with defaults: CSS styles it like any node, and the defaults are the lowest layer, so an app's skin wins. A native widget registers with `RfNativeWidgetInfo` in the same entry (the C plugin `examples/plugins/gauge/gauge.c` does it).

```rust
// from: templates/plugin/src/lib.rs#widget
/// `tag-chip`: a `text` with a look of its own. The defaults are the
/// lowest layer of the cascade: the app's CSS and skin change every one
/// (`tag-chip { background-color: var(--rf-accent) }`), and `:hover`,
/// transitions and `::part` work as on any node.
fn register_chip(p: &Plugin) -> Result<(), RfResult> {
    let field = |name: &'static str, value: &'static str| {
        let mut f: RfField = unsafe { std::mem::zeroed() };
        (f.name, f.nameLength) = text(name);
        f.value.r#type = RF_VALUE_TYPE_STRING;
        (f.value.string, f.value.stringLength) = text(value);
        f
    };
    let defaults = [
        field("padding", "2px 8px"),
        field("border-radius", "9px"),
        field("background-color", "#3a3f48"),
        field("font-size", "11px"),
        field("role", "status"),
    ];
    let mut info: RfTypeCreateInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    (info.name, info.nameLength) = text("tag-chip");
    (info.base, info.baseLength) = text("text");
    (info.doc, info.docLength) = text("A small label with a count or a word (the tags plugin).");
    (info.pDefaults, info.defaultCount) = (defaults.as_ptr(), defaults.len() as u32);
    let mut ty = 0;
    check(unsafe { (p.api.rfRegisterType)(p.context, &info, &mut ty) })?;
    Ok(())
}
```

### 4. Functions for bindings and scripts

Write each function in the plugin's spec (`tags.rfspec`), then let rf-gen write `src/functions.rs` and the C header `tags.h`: `cargo run -p rf-gen -- --plugin <path>/tags.rfspec --rust <path>/src/functions.rs` from a clone of renderfi. Implement the function as `extern "C"`:

```rust
// from: templates/plugin/src/lib.rs#function
/// Show a count on a chip (tags.rfspec). An `extern "C"` function: a C
/// app that links the plugin in calls it by its name, and the registry
/// gives it to script hosts and to apps that load the plugin at run time.
///
/// # Safety
///
/// `context` is a live context, on its owner thread, and the plugin is
/// installed in it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTagsSetCount(context: RfContext, node: RfNode, count: u32) -> RfResult {
    let api = rf_plugin::api();
    let number = count.to_string();
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    v.r#type = RF_VALUE_TYPE_STRING;
    (v.string, v.stringLength) = text(&number);
    let (name, len) = text("text");
    unsafe { (api.rfSetProperty)(context, node, (api.rfIntern)(context, name, len), &v) }
}
```

### 5. Use it from an app

Linked in, from Rust:

```rust
// from: templates/plugin/tests/host.rs#static
/// A Rust app links the plugin in: one call at start.
#[test]
fn linked_into_the_app() {
    let ctx = context();
    assert_eq!(unsafe { rfInstallPlugin(ctx, &rf_plugin_tags::PLUGIN.info()) }, RF_SUCCESS);
    let (before, after) = use_the_chip(ctx);
    assert_eq!(after - before, 24.0, "the padding of the app's CSS");
    unsafe { rfDestroyContext(ctx) };
}
```

From a folder: the library next to its manifest, loaded with `rfLoadPlugins`; `rfReloadPlugin` runs a new build in place.

```rust
// from: templates/plugin/tests/host.rs#dynamic
/// An app loads the plugins of a folder: each `*.rfplugin` with its
/// library. A hot reload runs the new build; an unload takes it all away.
#[test]
fn loaded_from_a_folder() {
    // the folder: the library next to its manifest
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out/plugins/tags");
    std::fs::create_dir_all(&folder).unwrap();
    let lib = library();
    std::fs::copy(&lib, folder.join(lib.file_name().unwrap())).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tags.rfplugin"), folder.join("tags.rfplugin")).unwrap();

    let ctx = context();
    let path = folder.parent().unwrap().to_str().unwrap();
    let mut load: RfPluginLoadInfo = unsafe { std::mem::zeroed() };
    load.sType = RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO;
    (load.path, load.pathLength) = s(path);
    load.flags = RF_PLUGIN_LOAD_COPY_BIT; // a copy is loaded: the file can be built again
    let mut loaded = 0;
    assert_eq!(unsafe { rfLoadPlugins(ctx, &load, &mut loaded) }, RF_SUCCESS);
    assert_eq!(loaded, 1);
    let (before, after) = use_the_chip(ctx);
    assert_eq!(after - before, 24.0);

    let (name, len) = s("tags");
    assert_eq!(unsafe { rfReloadPlugin(ctx, name, len) }, RF_SUCCESS, "a hot reload");
    let (id, idl) = s("c");
    let mut chip = 0;
    assert_eq!(unsafe { rfGetNodeById(ctx, id, idl, &mut chip) }, RF_SUCCESS, "the chip stays");
    assert_eq!(unsafe { rfUnloadPlugin(ctx, name, len) }, RF_SUCCESS);
    let (f, fl) = s("rfTagsSetCount");
    let mut info: RfFunctionInfo = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfFindFunction(ctx, f, fl, &mut info) }, RF_EMPTY, "the function went with the plugin");
    unsafe { rfDestroyContext(ctx) };
}
```

A C app that links it in gets its install table from `rf-gen --static-plugins tags.rfplugin --out rf_static_plugins.c` ([Loading plugins in an app](plugins.md#loading-plugins-in-an-app)).

## Check it works

```sh
cargo test --release           # in your repository: the host links it in, loads it, reloads and unloads it
scripts/check_templates.sh     # in renderfi: builds and tests the template
```

For a native widget type, also run the checklist of native widgets on it (`rfCheckNativeWidgets`, see [native-widgets.md](native-widgets.md#the-checklist)).

## Common mistakes

- **Three different names.** The manifest, the macro and the spec must name the plugin the same way, and `library` must be the crate's file name (`-` becomes `_`).
- **Editing `src/functions.rs` or the header.** They are written by rf-gen from the spec.
- **Keeping state outside the owner.** A hot reload installs the plugin again: register types and functions in the entry, every time.
- **Loading the file you build.** Use `RF_PLUGIN_LOAD_COPY_BIT`, so the next build can replace the file (Windows needs it).
- **Calling renderfi directly from the plugin.** Use `rf_plugin::api()`: a plugin library has no renderfi code of its own.
