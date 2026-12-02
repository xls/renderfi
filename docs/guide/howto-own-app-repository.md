# How to start your own app in its own repository

**Goal**: a new app in a repository of its own, that depends on renderfi, opens a window, keeps its markup and CSS in files, has its own component and native widget, and runs its tests with no window.

Start from `templates/app`. It builds outside the renderfi workspace, as your repository will, with its own `Cargo.lock`. Its [README](../../templates/app/README.md) lists the files.

## Steps

### 1. Copy the template

Copy `templates/app` to a new repository. Give the package its name in `Cargo.toml`, and rename `my_app` in `src/main.rs` and `tests/app.rs`.

### 2. Point the dependencies at renderfi

In the template the crates come by path. In your repository use the `git` lines next to them. One repository holds all the crates, so each line names the same `git`; add `rev = "..."` to pin a commit.

```toml
[dependencies]
renderfi = { git = "https://github.com/xls/renderfi" }
rf-app = { git = "https://github.com/xls/renderfi" }
rf-platform = { git = "https://github.com/xls/renderfi" }
rf-widgets = { git = "https://github.com/xls/renderfi" }
```

renderfi has no dependencies from crates.io, so the build needs no network after the clone.

### 3. Build the UI once, for the window and the tests

`src/lib.rs` makes the `Ui`: widget types first, then the app's native widget, its components, its stylesheet and its page. The window and the tests call the same function.

```rust
// from: templates/app/src/lib.rs#build
/// Make the UI: the widgets, the app's own types, its style and its page.
/// Types come first: markup that uses a type needs it.
pub fn ui() -> Ui {
    let mut ui = Ui::new();
    // rf-widgets: the widget types (button ...), their look and their behaviour.
    // `attach` puts the behaviour into the UI: `ui.input` and `ui.update` run it.
    let widgets = rf_widgets::Widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widgets");
    dial::register(&mut ui); // a native widget of this app
    ui.load_components(COMPONENTS).expect("components.rfml"); // markup components
    ui.set_stylesheet("app", STYLE).expect("ui.css");
    let root = ui.load_markup(PAGE).expect("ui.rfml");
    ui.set_root(root).expect("root");
    widgets.attach(&mut ui);
    ui
}
```

### 4. The window

`rf_app::run` runs the loop; `AppWindow` is a window with its renderer, frame clock and clipboard. Input goes in, actions come out, the app decides.

```rust
// from: templates/app/src/main.rs#main
use rf_app::{AppWindow, Flow};
use rf_platform as pf;

struct App(Option<AppWindow>);

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "My app".into(), width: 640, height: 360, app_id: "com.example.my-app".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        self.0 = Some(AppWindow::open(platform, &desc, my_app::ui(), None)?);
        Ok(())
    }

    /// One window event: input goes in, actions come out.
    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(win) = &mut self.0 else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        for a in win.event(&event) {
            my_app::action(&mut win.ui, &a);
        }
        Flow::Continue
    }

    /// Update and draw, only when something changed or moves.
    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let Some(win) = &mut self.0 else { return Flow::Exit };
        win.draw();
        Flow::Continue
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.0.as_ref()?.timeout()
    }
}

fn main() {
    if let Err(e) = rf_app::run(App(None)) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
```

`cargo run --release` opens it. `RF_TOOLS=1` adds the inspector and the profiler. The loop and its parts are in [app-loop.md](app-loop.md).

### 5. Add screens, components and widgets

- Markup and CSS: `assets/ui.rfml`, `assets/ui.css` ([markup.md](markup.md), [css.md](css.md)).
- State: signals and bindings ([state.md](state.md)).
- A component: [How to make a reusable component in markup](howto-markup-component.md).
- A widget that draws: [How to make a CSS-aware native widget](howto-css-aware-native-widget.md).
- Files from disk with hot reload, or one binary with its assets: [assets.md](assets.md).

## Check it works

```sh
cargo test --release      # in your repository: headless, writes pictures to out/
scripts/check_templates.sh   # in renderfi: builds and tests the template
```

The picture tests draw with the CPU renderer. It needs `third_party/fatmap` in renderfi (`sh scripts/bootstrap.sh` there), which a `git` dependency does not have. Run those tests against a local clone (path dependencies, or a `[patch]` of the git ones). The app itself draws with the GPU and needs nothing more.

## Run it on iOS and Android

Nothing in the app changes: `rf_app::run` starts it the way each system
wants. renderfi's build scripts build the project of the folder they run
in, so run them from your repository with a clone of renderfi:

```sh
../renderfi/scripts/build_ios.sh my-app --sim --run        # the iOS simulator (a Mac with Xcode)
../renderfi/scripts/build_ios.sh my-app --device --run     # an iPhone or iPad
../renderfi/scripts/build_android.sh my-app --sim --run    # the Android emulator
../renderfi/scripts/build_android.sh my-app --device --run # an Android phone over adb
```

The scripts find the package as cargo does, make the `.app` or the APK in
`out/`, sign, install and start it. The Android activity comes from the
rf-platform your project depends on (a path or a git dependency). What to
install, and what works on each system: [ios.md](../platforms/ios.md),
[android.md](../platforms/android.md).

Release builds for each system: the skill `build-and-ship` and the pages in `docs/platforms`.

## Common mistakes

- **Markup before its types.** Install the widgets, register native types and load components before `load_markup`.
- **Forgetting `widgets.attach`.** Without it the rf-widgets controls draw but do not react.
- **App logic in the window loop.** Keep it in `action` in the library, so the tests run it too.
- **A copy of the renderfi workspace.** Depend on the crates; do not copy them.
