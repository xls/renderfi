---
name: write-a-plugin
description: Write a renderfi plugin (widget types, a text or image provider, functions for bindings and scripts) in C, C++ or Rust, and load it into an app linked in (static) or from a folder (dynamic, with hot reload). Use when you add a plugin, a provider (rfAddTextProvider, rfAddImageProvider, TextProvider), a plugin spec (.rfspec) with functions, a .rfplugin manifest, or load plugins in an app, a script host or the language server.
---

# Write a plugin

A plugin is one piece of code that adds widget types, providers and functions. The same code is linked into an app (static) or loaded from a folder at run time (dynamic). Read [plugins.md](../../../docs/guide/plugins.md) first. The examples are `examples/plugins/gauge` (C), `examples/plugins/meter` (Rust) and `examples/plugins/app` (an app that uses both, both ways).

## Choose first

| you need | write |
|---|---|
| a control for one app | not a plugin: a component or a native widget in the app (the skill `add-custom-widget`) |
| widgets or codecs that several apps load, or that people add without a rebuild | a plugin |
| other text shaping or glyph outlines for a family | a text provider in a plugin |
| a file format | an image provider in a plugin |
| functions that scripts and bindings call | a plugin spec (`<name>.rfspec`) |

## Start from the template

A plugin in its own repository starts from `templates/plugin`: a crate on `rf-plugin` built as `rlib`, `cdylib` and `staticlib`, a widget type, a spec with a function, a manifest, and a host test that links it in, loads it from a folder, hot reloads and unloads it. Follow [Ship a widget as a plugin from its own repository](../../../docs/guide/howto-plugin-repository.md). `scripts/check_templates.sh` builds and tests it.

## Steps

1. **The manifest** `<name>.rfplugin` next to the library: `name` (a C identifier), `version`, `library`, `widgets`, `providers`, `spec`, `uninstall yes` when there is an exit. See `examples/plugins/gauge/gauge.rfplugin`.
2. **The entry.** In C include `renderfi/renderfi_plugin.h` and write `RF_PLUGIN_INSTALL(name) { ... }`. In Rust depend on `rf-plugin` only, give the crate `crate-type = ["rlib", "cdylib"]`, and use `rf_plugin::plugin!`.
3. **Register in the entry**: types (`rfRegisterType`), providers (`rfAddTextProvider`, `rfAddImageProvider`), functions (`rf_plugin_<name>_register_functions`, which rf-gen writes). The plugin's owner is current: all of it goes with the plugin.
4. **Functions**: write `<name>.rfspec` with the syntax and the marks of `spec/renderfi.rfspec`. Names start with `rf`. Run rf-gen. Never edit the generated header or `functions.rs`.
5. **Build both ways** and load it: `rfInstallPlugin` (static; for C the table of `rf-gen --static-plugins`), `rfLoadPlugins` (dynamic).
6. **Test without a window**: load, use the widget, call the functions, reload, unload, and check what changes. Like `examples/plugins/app/main.c` and `examples/plugins/meter/tests/static_install.rs`.

## The entry in C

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

## The entry in Rust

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

A Rust app links it in:

```rust
// from: examples/plugins/meter/tests/static_install.rs#install-static
/// A Rust app links the plugin in: one call at start.
unsafe fn install_meter(ctx: RfContext) -> RfResult {
    unsafe { rfInstallPlugin(ctx, &rf_plugin_meter::PLUGIN.info()) }
}
```

## Load plugins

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

## Commands

```sh
cargo run -p rf-gen                                   # the headers of the example plugins, with the core outputs
cargo run -p rf-gen -- --plugin examples/plugins/gauge/gauge.rfspec
cargo run -p rf-gen -- --static-plugins examples/plugins/gauge/gauge.rfplugin --out out/plugins/rf_static_plugins.c
cargo run -p rf-gen -- --merge examples/plugins/gauge/gauge.rfspec --out out/merged
scripts/build_plugin_example.sh                       # both plugins both ways, the app both ways, its test
cargo test --release -p rf-plugin-meter
cargo test --release -p rf-capi --test plugin_loading
cargo test --release -p rfml-language-server
```

On Windows: `scripts\build_plugin_example.cmd`.

## Rules

- **Same code, two link modes.** No `#ifdef` for the link mode in plugin code: `renderfi_plugin.h` and `rf-plugin` hide it. A dynamic plugin calls the API only through the table its entry loads.
- **Find before you make.** A hot reload runs the entry again (`reload` is 1). Find the nodes you made with `rfGetNodeById`; register types, providers and functions again under the same names.
- **Provider callbacks run on any thread**, also at the same time. Keep them free of global state without a lock, and fast.
- **Libraries are never closed.** Do not count on a library being unloaded; free what you own in the exit.
- **Script hosts** bind the plugin's functions from the registry after they load plugins (`rf_as_host --plugins DIR`). Load native plugins before the scripts that call them.
- **The language server** loads plugins too: `rfml-language-server --plugins DIR`. Its test is `crates/rf-lsp/server/tests/plugins.rs`.
- Text: simple English. Scripts: a `.sh` script that Windows users need has `.ps1` and `.cmd` twins.
