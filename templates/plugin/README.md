# rf-plugin-tags: a widget as a renderfi plugin, in a repository of its own

A plugin crate to start from. It adds the widget type `tag-chip` and a
function, `rfTagsSetCount`, that every binding and script host can call.
One crate builds three ways:

| build | file | used by |
|---|---|---|
| `rlib` | the crate | a Rust app links it in: `rfInstallPlugin(ctx, &rf_plugin_tags::PLUGIN.info())` |
| `staticlib` | `librf_plugin_tags.a` | a C or C++ app links it in (`rf-gen --static-plugins tags.rfplugin` writes the install table) |
| `cdylib` | `librf_plugin_tags.so`, `.dll`, `.dylib` | any app loads it from a folder with `rfLoadPlugins`, next to `tags.rfplugin`, and can hot reload it |

| file | what it is |
|---|---|
| `src/lib.rs` | the entry (`rf_plugin::plugin!`), the widget type, the function |
| `tags.rfspec` | the plugin's functions, in the syntax of renderfi's spec |
| `src/functions.rs`, `tags.h` | written by rf-gen from `tags.rfspec`: do not edit |
| `tags.rfplugin` | the manifest: name, library, widgets, spec |
| `tests/host.rs` | a host: the plugin linked in, then loaded from a folder, hot reloaded and unloaded |

## Start a new plugin from it

1. Copy this folder to a new repository.
2. In `Cargo.toml` give the package its name and replace each `path`
   dependency with the `git` line above it.
3. Choose the plugin's name (a C identifier): the `name` in
   `tags.rfplugin`, in `rf_plugin::plugin!` and in the `api` line of the
   spec. Name the `library` in the manifest after the crate (`-` becomes `_`).
4. After a change of the spec, write the files again from a clone of
   renderfi: `cargo run -p rf-gen -- --plugin <your folder>/tags.rfspec --rust <your folder>/src/functions.rs`.
5. `cargo test --release` builds the plugin and runs the host.

## Read next

- [Ship a widget as a plugin from its own repository](../../docs/guide/howto-plugin-repository.md)
- [Plugins](../../docs/guide/plugins.md): manifests, providers, static and dynamic loading, hot reload
