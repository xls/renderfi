---
name: build-renderfi-app
description: Start and build an app with renderfi, in Rust or through a binding (C, C++, Python, Swift). Use when you write a new renderfi app or add a screen, markup, CSS, components, state, actions, assets, the inspector or the profiler to one.
---

# Build a renderfi app

renderfi shows a tree of nodes that you write as markup (RFML) and CSS. The UI has no scripts. Input goes in, named actions come out, and your code decides what to do. Read [the guide's first page](../../../docs/guide/README.md) before you start: it has the model in six lines. Then [start here](../../../docs/guide/start-here.md): one table from each part of your app (state, lists, observers, timers, network, storage, dates, routes, forms, animation, gestures, drag and drop, the tools, tests) to the crate and function that does it.

## Steps

1. **Get the CPU renderer once, for tests and pictures.** `sh scripts/bootstrap.sh` (Windows: `scripts\bootstrap.cmd` or `scripts\bootstrap.ps1`). A default build draws with the GPU only; `Ui::render`, `render_to_image` and the fallback without a GPU need the feature `cpu-renderer` (rf-testkit turns it on in tests).
2. **Pick the language.** Rust uses the crates by path. C, C++, Python and Swift use the C library (`rf-capi`): see [bindings.md](bindings.md).
3. **Write the markup and the CSS first, with no window.** Load it, render a PNG, print the tree and the warnings. This is the fastest loop, and it is how you check your own work.
4. **Add state and actions.** Keep the state in your own struct. Show it with data bindings (`ui.set_data`, `ui.set_list`). Handle the actions that `ui.input` returns.
5. **Put it in a window.** Use `rf_app::AppWindow` or `rf_app::run`. Write the loop by hand only when the app does work between the steps.
6. **Look at it with the tools.** `RF_TOOLS=1` adds the inspector and the profiler with no code.
7. **Test it headless** with `rf-testkit`: see the skill `test-and-debug`.

## Start from the template

A new app in its own repository starts from `templates/app`: a window, markup and CSS files, a component, a native widget that follows CSS, actions and headless tests. Follow [Start your own app in its own repository](../../../docs/guide/howto-own-app-repository.md). To build the UI in code with no markup (Rust, C++, Python), follow [Build a UI in code, without markup](../../../docs/guide/howto-ui-without-markup.md). The other how-tos are listed in [the guide](../../../docs/guide/README.md#how-to-guides).

## A first program

It loads markup, lays it out and writes a picture. No window, no GPU.

```rust
// from: crates/renderfi/examples/guide_hello.rs#hello
const HELLO: &str = r##"
<box style="flex-direction: column; gap: 10; padding: 20; background-color: #1d1f23; color: #d8dbe0">
  <style>
    .title { font-size: 22; font-weight: bold }
    .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42; cursor: pointer }
    .btn:hover { background-color: #454953 }
  </style>
  <text class="title">Hello renderfi</text>
  <text text={msg}>Click the button.</text>
  <box class="btn" on-click="hello">Say hello</box>
</box>"##;

/// Load markup, lay it out and write a PNG. No window, no GPU.
pub fn hello_png(path: &Path) -> std::io::Result<()> {
    let mut ui = Ui::new();
    let root = ui.load_markup(HELLO).unwrap_or_else(|problems| {
        for p in &problems {
            eprintln!("markup {p}"); // "line:col: message"
        }
        panic!("the markup has errors");
    });
    ui.set_root(root).unwrap();
    ui.render_to_image(path, &renderfi::ImageOptions::new(480, 170))?; // logical size; the format comes from the extension
    println!("{}", ui.dump_tree()); // the layout as text
    for warning in ui.take_warnings() {
        eprintln!("warning: {warning}"); // bad CSS values and the like
    }
    Ok(())
}
```

```sh
cargo run --release -p renderfi --example guide_hello             # writes out/guide/hello.png
cargo run --release -p renderfi --example guide_hello -- window   # the same UI in a window
```

The window version of this program is the region `window` of `crates/renderfi/examples/guide_hello.rs`. The full loop with widgets, the clipboard and the frame clock is the region `app` of `crates/renderfi/examples/guide_app.rs`.

## Where each part is explained

| part | read | example |
|---|---|---|
| the app loop, `AppWindow`, `rf_app::run`, renderers | [app-loop.md](../../../docs/guide/app-loop.md) | `crates/renderfi/examples/guide_app.rs`, `examples/web_hello/src/main.rs` |
| markup, data binding, `repeat`, actions | [markup.md](../../../docs/guide/markup.md) | `crates/renderfi/examples/guide_api.rs` |
| CSS, and what is not supported | [css.md](../../../docs/guide/css.md), [parity.md](../../../docs/parity.md) | `apps/showcase` |
| components (`<component>`, props, slots, scoped style) | [components.md](../../../docs/guide/components.md) | `examples/components/main.rfml` |
| widgets, docking | [widgets.md](../../../docs/guide/widgets.md) | `crates/renderfi/examples/guide_widgets.rs` |
| recipes (forms, lists, dialogs, menus, drag to reorder) | [cookbook.md](../../../docs/guide/cookbook.md) | `crates/renderfi/examples/guide_forms.rs` |
| files, one binary with its assets, hot reload | [assets.md](../../../docs/guide/assets.md) | `crates/renderfi/examples/guide_assets.rs` |
| network and storage | [networking.md](../../../docs/guide/networking.md) | `examples/net_demo/src/lib.rs` |
| themes, languages, skins | [themes-and-languages.md](../../../docs/guide/themes-and-languages.md), [skinning.md](../../../docs/guide/skinning.md) | `examples/modeler/themes` |
| undo, form validation | [app-kit.md](../../../docs/guide/app-kit.md) | `crates/renderfi/examples/guide_appkit.rs` |
| a real app | [custom-widgets-modeler.md](../../../docs/guide/custom-widgets-modeler.md) | `apps/modeler/src/main.rs` |

## State and actions

- The state that the UI shows is in **signals**: values with a name (`user.name`, `todos`). Markup reads them in braces, also in expressions (`{count(todos, "done")} of {len(todos)}`), and writes them with `{bind path}` and handlers (`on-click={open = !open}`). Code writes them with `ui.set_data` and `ui.set_list`. Only the readers of a written signal change. Read [state.md](../../../docs/guide/state.md) first.
- A value that follows from other values is an expression or a computed signal (`ui.set_computed`), never code that copies values. A watch (`ui.watch`) is only for work outside the UI (save, send).
- An action has the name you wrote in the markup (`on-click="file.save"`) and facts about what happened (`node`, `target`, `event`, `x`, `y`, `key`).
- A row of a list sends its key in the action name: bind `on-click={item.open}` and give the row the field `open` with the value `open:` and the key.
- Setting a property from code never sends an action.
- Other threads change the UI through `ui.signal_sender()` or `ui.remote()`. They never touch the `Ui`.
- When something does not update, read `ui.dump_signals()`: every signal with its value and who reads it.

`crates/renderfi/examples/guide_state.rs` has small, complete examples. The region `state` of `crates/renderfi/examples/guide_port.rs` is a ported React app: the state in signals, and code only for two actions.

## The inspector and the profiler

| start the app with | what you get |
|---|---|
| `RF_TOOLS=1` | the developer tools in every app window, with no code (needs rf-app's `tools` feature, on by default) |
| `RF_INSPECT=1` | the inspector and the inspection protocol. `rf-inspect` (the package `rf-inspect-cli`) talks to the app from a terminal or an agent |
| `RF_PROFILE=open` | the profiler records from the start and shows its viewer. Ctrl+Shift+P shows and hides it |
| `RF_SHOW_FPS=1` | one line per second: frames, missed frames, input to screen time |

Read [inspecting.md](../../../docs/guide/inspecting.md) and the part "It is slow" of [troubleshooting.md](../../../docs/guide/troubleshooting.md#it-is-slow). Every variable is in [environment.md](../../../docs/guide/environment.md).

## Rules

- Call `ui.take_warnings()` after every load and update while you build. It names bad CSS, missing pictures and attributes that were left out.
- Call `ui.update(w, h)` before input: input hits the layout of the last update.
- Markup has one root element.
- With widgets, give input to `widgets.input` and not to `ui.input`.
- `var()` works in stylesheets and `<style>`, not in `style="..."`.
- Check without pixels first: `ui.dump_tree()` and `ui.dump_accessibility()`.
- An agent must not open windows or send input to the desktop to check its work. Use the headless paths: a PNG, the tree dump, `rf-testkit`.
- When something does not work, read [troubleshooting.md](../../../docs/guide/troubleshooting.md) before you change code.
