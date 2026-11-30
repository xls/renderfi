# Plugins: widgets, providers and functions from code of your own

A plugin is code that adds things to a renderfi UI: widget types, providers that replace a core part (text shaping and glyph outlines, image codecs), and functions that every binding and script host can call. One plugin is one piece of code. You choose at build time how it gets into the app:

| link mode | what it is | how the app gets it |
|---|---|---|
| static | Rust: a crate dependency, usually behind a Cargo feature. C and C++: a static library or object file. | The app installs it at start: `rfInstallPlugin` with the plugin's entry. For C, `rf-gen --static-plugins` writes the table that does it. |
| dynamic | A shared library (`.so`, `.dll`, `.dylib`) next to its manifest in a folder. | The app calls `rfLoadPlugins` with the folder. It can unload the plugin and hot reload it. |

The plugin's code is the same in both modes. In the dynamic mode it calls the library through a table of function pointers that its entry gets (`getProcAddress`), so a plugin library links no renderfi code of its own.

Each plugin gets an owner ([plugins, owners and hot reload](scripting.md#plugins-and-hot-reload)). What the plugin registers while it installs belongs to that owner: its types, providers, functions, nodes, stylesheets and images. Unloading the plugin removes all of it. A hot reload installs the new code between `rfBeginOwnerReload` and `rfEndOwnerReload`, so what it registers again stays in place and the rest goes.

The examples are in `examples/plugins`:

| folder | what it is |
|---|---|
| `examples/plugins/gauge` | a plugin in C: a native widget (`plugin-gauge`), a text provider ("Gauge Digits") and two functions |
| `examples/plugins/meter` | a plugin crate in Rust: a widget type (`plugin-meter`), a PGM image decoder and a function |
| `examples/plugins/app` | a C app that uses them, built with the gauge linked in and built to load the folder of both plugins |

## The manifest

A plugin has a manifest: a small text file `<name>.rfplugin` next to its library. `rfLoadPlugins` reads it, `rf-gen --static-plugins` reads it, and the language server reads it. This is `examples/plugins/gauge/gauge.rfplugin`:

```text
name gauge
version 0.1.0
library gauge
widgets plugin-gauge
providers text:Gauge Digits
spec gauge.rfspec
uninstall yes
```

| key | meaning |
|---|---|
| `name` | Required. A C identifier. The entry of the plugin is `rf_plugin_<name>_install`. |
| `version` | For people and tools. |
| `library` | The base name of the library file: `gauge` is `libgauge.so`, `gauge.dll` or `libgauge.dylib` in the folder of the manifest. A name with its extension is used as it is. Without it, the name. |
| `widgets`, `providers` | Lists separated by commas, for tools (`rfEnumeratePlugins` gives them back). |
| `spec` | The plugin's spec (its functions), for rf-gen. |
| `uninstall` | `yes` when the plugin has an exit, `rf_plugin_<name>_uninstall`. |

## A plugin in C

Include `renderfi/renderfi_plugin.h` in place of `renderfi.h`, and write the entry with `RF_PLUGIN_INSTALL(name)`:

```c
// from: examples/plugins/gauge/gauge.c#includes
#define RF_PLUGIN_GAUGE_IMPLEMENTATION /* the calls with values and the registration */
#include "renderfi/renderfi_plugin.h" /* in place of renderfi.h */
#include "gauge.h"                    /* generated from gauge.rfspec */
```

```c
// from: examples/plugins/gauge/gauge.c#entry
RF_PLUGIN_INSTALL(gauge) {
    RfContext context = pContext->context;
    RfResult r;
    g_level = rfIntern(context, "level", 5);
    if ((r = register_widget(context)) < 0) return r;
    if ((r = register_digits(context)) < 0) return r;
    /* rfGaugeSetLevel and rfGaugeGetLevel, for script hosts */
    return rf_plugin_gauge_register_functions(context);
}

RF_PLUGIN_UNINSTALL(gauge) {
    /* the owner takes the widget type, the provider and the functions away;
     * this plugin keeps nothing else */
    (void)pContext;
}
```

The entry gets an `RfPluginContext`: the context, the plugin's owner (it is current during the call), `getProcAddress`, the plugin's name and folder, and `reload` (1 in a hot reload). Return a negative code when something fails: then nothing of the plugin stays.

Build the same file two ways:

```sh
cc -c -Iinclude -Iexamples/plugins/gauge examples/plugins/gauge/gauge.c -o gauge.o
cc -shared -fPIC -DRF_PLUGIN_DYNAMIC -Iinclude -Iexamples/plugins/gauge examples/plugins/gauge/gauge.c -o libgauge.so
```

Without `RF_PLUGIN_DYNAMIC` every `rf*` call is a plain call into the library the app links. With it, every `rf*` call goes through the table `rf_plugin_api`, which the entry loads first. Both come from `include/renderfi/renderfi_plugin.h`, which rf-gen writes from the spec.

## A plugin in Rust

A plugin crate depends on `rf-plugin` only: the C ABI as Rust types (generated from the same spec), the table of functions, and the macro that makes the entry. It calls the library through `p.api`, so its cdylib has no renderfi code in it. Give the crate both crate types:

```toml
[lib]
crate-type = ["rlib", "cdylib"]

[dependencies]
rf-plugin = { path = "path/to/renderfi/crates/rf-plugin" }
```

```rust
// from: examples/plugins/meter/src/lib.rs#plugin
use rf_plugin::abi::*;
use rf_plugin::{Plugin, check, text};
use std::ffi::c_void;

/// The calls with values and the registration of the functions of
/// meter.rfspec (written by rf-gen).
mod functions;

fn install(p: &Plugin) -> Result<(), RfResult> {
    register_meter(p)?;
    register_pgm(p)?;
    check(functions::register_functions(p.api, p.context))?;
    Ok(())
}

rf_plugin::plugin! { name: meter, version: "0.1.0", widgets: "plugin-meter", providers: "image:pgm", install: install }
```

`rf_plugin::plugin!` makes `rf_plugin_meter_install` for the dynamic mode, catches panics at the C boundary, and makes `PLUGIN` for the static mode. A Rust app links the plugin in with one call:

```rust
// from: examples/plugins/meter/tests/static_install.rs#install-static
/// A Rust app links the plugin in: one call at start.
unsafe fn install_meter(ctx: RfContext) -> RfResult {
    unsafe { rfInstallPlugin(ctx, &rf_plugin_meter::PLUGIN.info()) }
}
```

## Loading plugins in an app

Static: the table that `rf-gen --static-plugins` writes from the manifests installs the plugins linked into a C or C++ app. Dynamic: `rfLoadPlugins` loads the plugins of a folder. The example app does one or the other:

```c
// from: examples/plugins/app/main.c#load-plugins
#ifdef RF_STATIC_PLUGINS
    (void)folder;
    CHECK(rf_install_static_plugins(ctx)); /* the plugins linked into this app */
#else
    RfPluginLoadInfo load;
    uint32_t loaded = 0;
    memset(&load, 0, sizeof load);
    load.sType = RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO;
    load.path = folder; /* each *.rfplugin in it and in its subfolders */
    load.pathLength = strlen(folder);
    load.flags = RF_PLUGIN_LOAD_COPY_BIT; /* the files can be built again while the app runs */
    CHECK(rfLoadPlugins(ctx, &load, &loaded));
    printf("loaded %u plugins from %s\n", loaded, folder);
#endif
```

```sh
cargo run -p rf-gen -- --static-plugins examples/plugins/gauge/gauge.rfplugin --out out/plugins/rf_static_plugins.c
```

| function | what it does |
|---|---|
| `rfInstallPlugin` | Installs a plugin that is linked into the app: makes its owner, calls its entry. |
| `rfLoadPlugins` | Loads each `*.rfplugin` of a folder and of its direct subfolders (or one manifest): opens the library, calls the entry. A plugin that fails becomes an error diagnostic (`rfNextDiagnostic`) that names its manifest; the others load. |
| `rfReloadPlugin` | Hot reload. A dynamic plugin is opened again from a copy of its file, so the new build runs. A static plugin runs the same code again. When the new code fails, the old code stays. |
| `rfUnloadPlugin` | Calls the exit, then destroys the owner: the plugin's nodes, the nodes of its types, its providers and its functions go. |
| `rfEnumeratePlugins` | The plugins that are loaded, with their manifests, widgets, providers and owners. |

`RF_PLUGIN_LOAD_COPY_BIT` loads a copy of each library, so the file can be built again while the app runs. On Windows a loaded file cannot be written, so hot reload needs it there.

A library is never closed, not even after an unload. The render thread and the image workers may still hold a provider of its code for a moment. A reload costs the memory of the old copy until the app ends.

## Providers

A provider replaces a core part with code of the plugin. It belongs to the owner that is current, like a type: it goes with the plugin.

### Text: shaping and glyph outlines

A text provider is a face of a font family whose glyphs, advances, kerning, shaping and outlines come from code. `font-family` picks it by its family name. When the family has faces already, the provider wins over a face of the same weight and slant. A collection without providers runs none of this code.

From C, `rfAddTextProvider` takes an `RfTextProviderInfo`: the family, the weight and slant, the metrics in font units, and the callbacks `glyph`, `advance`, `outline` (required), `kerning` and `shape` (optional). `shape` gets each run of one font and one style and may change glyphs or join them into ligatures. The callbacks run on any thread, also at the same time. The gauge plugin draws its digits as seven segments this way (`register_digits` in `examples/plugins/gauge/gauge.c`).

In Rust, a provider implements `rf_text::TextProvider` and goes into the font collection with `ui.fonts_mut().add_provider(provider, family, desc)`. rf-text itself is the default provider: `rf_text::Font` implements `TextProvider`, so a provider that only shapes in another way can keep a `Font` and pass the other calls on.

One provider can be the last fallback of the collection: `ui.fonts_mut().set_cluster_fallback(Some(provider))`. Layout then gives it, as text, each grapheme cluster that no face has and each emoji that no colour face has, with `TextProvider::cluster`; the provider gives one glyph for it. Such a provider gives its glyphs as pixels, not outlines: `glyph_kind` says `GlyphKind::Bitmap`, `pixels` gives premultiplied pixels for a size (the renderers keep them in the colour glyph atlas) and `uses_foreground` says whether they take the text colour. The web build uses this to let the browser draw emoji and scripts (`crates/rf-app/src/web_text.rs`). A collection without a cluster fallback runs none of this code.

### Images: decoders and encoders

From C, `rfAddImageProvider` takes an `RfImageProviderInfo`: an id, file extensions, and the callbacks `sniff`, `decode`, `encode` and `release`. Images of the format then load like the built-in ones (`src`, `rfLoadImage`), and `rfRenderToImage` writes the extension. A provider with the id of a built-in codec (`png`, `jpeg`) replaces it while it is there; after an unload the built-in one is back. The meter plugin reads PGM files this way (`register_pgm` in `examples/plugins/meter/src/lib.rs`).

In Rust, implement `rf_image::DecoderProvider` and add it with `ui.image_codecs_mut().add_decoder_first(Arc::new(decoder))` ([cookbook.md](cookbook.md) has an example).

## Functions of a plugin

Widget types, properties and actions of a plugin reach every binding and script host by name, like built-in ones. A plugin's own functions need a declaration. Write them in a spec of the plugin, with the syntax and the marks of `spec/renderfi.rfspec`. This is `examples/plugins/gauge/gauge.rfspec`:

```text
api gauge 0.1.0

fn rfGaugeSetLevel -> RfResult thread=owner "Set the level of a plugin-gauge node: 0 (empty) to 1 (full). Values out of range are clamped."
  in RfContext context ""
  in RfNode node ""
  in float level ""
end
```

The functions start with `rf`, and may use every type of the core spec. A plugin spec has no `type` blocks: a plugin registers its widget types when it runs.

```sh
cargo run -p rf-gen -- --plugin examples/plugins/gauge/gauge.rfspec
```

writes the plugin's C header (`examples/plugins/gauge/gauge.h`; `--c FILE` names another place, `--rust FILE` writes the Rust part). The example plugins of this repository are outputs of the plain `cargo run -p rf-gen`, so `--check` covers them. The header has:

- the types and the prototypes of the functions;
- for the plugin's own code (`#define RF_PLUGIN_GAUGE_IMPLEMENTATION`): a call of each function with values, and `rf_plugin_gauge_register_functions`, which puts them into the registry (`rfRegisterFunction`);
- for apps that load the plugin at run time: `rf_plugin_gauge_find_functions`, which gives the typed functions from the registry.

### Static mode: one header and one binding set

```sh
cargo run -p rf-gen -- --merge examples/plugins/gauge/gauge.rfspec --out out/merged
```

writes `renderfi/renderfi.h`, `renderfi/renderfi.hpp`, `renderfi.py`, `RenderFi.swift` and the AngelScript glue (`renderfi_as.h`, `renderfi_as.cpp`, `as.predefined`) for the core and the plugins together, laid out like `include` and `bindings`: compile with `-I out/merged`. An app that links its plugins in uses this set: a plugin function is then a method like the core's (`ui.gaugeSetLevel(node, 0.5)` in C++; a plugin spec may give its functions a group of their own, such as `group node.gauge words=Gauge` for `node.gauge.setLevel(0.5)`). Build the plugins' own code against their own headers, not against the merged one.

### Dynamic mode: the function registry

A loaded plugin puts its functions into the registry. Each entry has the name, the doc, the types of the arguments a script gives (`RF_VALUE_TYPE_BOOL`, `INT`, `FLOAT`, `STRING`, `COLOR`, `NODE`; the context is not one of them), the type of the result, a call with values (`RfFunctionCallFn`) and the typed C function. rf-gen writes the calls with values from the spec, so a host calls any function of any plugin without code per function. A function with a parameter that a script cannot give (a struct, an array) has no call with values: only its typed function exists. A C app finds the typed functions:

```c
// from: examples/plugins/app/main.c#call-functions
#ifdef RF_STATIC_PLUGINS
    /* linked in: call the plugin's functions by their names */
    CHECK(rfGaugeSetLevel(ctx, node(ctx, "g"), 0.75f));
    CHECK(rfGaugeGetLevel(ctx, node(ctx, "g"), &level));
#else
    /* loaded at run time: find the typed functions in the registry */
    RfGaugeFunctions gauge;
    memset(&gauge, 0, sizeof gauge);
    CHECK(rf_plugin_gauge_find_functions(ctx, &gauge));
    CHECK(gauge.rfGaugeSetLevel(ctx, node(ctx, "g"), 0.75f));
    CHECK(gauge.rfGaugeGetLevel(ctx, node(ctx, "g"), &level));
#endif
```

A script host binds the functions after it loads plugins, and again after a reload. The AngelScript host (`examples/angelscript/host.cpp`, `rf_as_host --plugins DIR`) binds each one as a global script function: `rfGaugeSetLevel` is `gaugeSetLevel(Node node, double level)`. One generic trampoline turns the arguments into values. A hot reload puts the new code under the same declaration; after an unload a call is a script error, and the declaration goes once no script uses it. Load native plugins before the scripts that call them: a script binds its calls when it is built.

## Completion and the language server

Completion (`rf-complete`) reads the live type registry. A widget of a plugin completes while the plugin is loaded, a hot reload with other properties shows the new attributes at once, and after an unload the tag is gone: the types of an owner that goes are retired (`TypeInfo::retired`), and completion skips them. `crates/rf-capi/tests/plugin_loading.rs` checks all three.

The language server `rfml-language-server` loads plugin libraries itself, so an editor completes the widgets of plugins without the app running:

```sh
cargo install --path crates/rf-lsp/server
rfml-language-server --plugins out/plugins/folder
```

`--plugins PATH` takes a folder or a manifest and can be given more than once; `--plugin-list FILE` reads a text file with one folder or manifest per line. Before each request the server loads again each plugin whose library file changed. [code-editor.md](code-editor.md#a-language-server-for-rfml-and-css) has the other options.

## Rules

- **The entry registers, the owner cleans up.** Register everything in the entry. Free in the exit only what the owner does not know of.
- **Find before you make.** In a hot reload (`reload` is 1) the nodes the plugin made are still there: find them with `rfGetNodeById` and make them only when they are missing.
- **Provider callbacks run on any thread**, also at the same time: no global state without a lock. Script hosts do not bind `rfAddTextProvider` and `rfAddImageProvider`; their callbacks are native code.
- **The web loads no libraries.** There `rfLoadPlugins` returns `RF_ERROR_FEATURE_NOT_PRESENT`: link the plugins in.
- **Lean core.** A plugin is the place for a feature that only some apps need. The core has the mechanisms: owners, the registry, the providers.

## Build and test the examples

```sh
scripts/build_plugin_example.sh                  # both plugins both ways, then the example app both ways (no window)
cargo test --release -p rf-plugin-meter          # the Rust plugin linked into a context
cargo test --release -p rf-capi --test plugin_loading
cargo test --release -p rfml-language-server     # the server loads a plugin, completes it, reloads it
scripts/build_angelscript_example.sh             # its test loads the gauge plugin into the script host
```

On Windows the script is `scripts\build_plugin_example.cmd` (or `.ps1`). The skill `write-a-plugin` in `.claude/skills/write-a-plugin` has the steps in short.
