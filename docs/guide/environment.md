# Environment variables

renderfi reads some environment variables whose names start with `RF_`. A variable changes a default, so that you can try something with no code change: another renderer, a log, the developer tools.

This page lists every variable. The list is made from one table in the code (`rf_util::env::VARS`), and a test fails when the page and the table differ.

## The rules

- **The API wins.** Each variable mirrors an API (the "API" column). A value that the app sets through the API is used, and the variable is only the default. Variables with no setting of their own have `rf_util::env::set`, which gives a variable a value for this process only.
- **One parser.** Every variable is read by `rf_util::env`, so the same words work everywhere.
  - A flag is on with `1`, `true`, `yes` or `on`. It is off with `0`, `false`, `no`, `off`, or an empty value. Letter case does not count.
  - A number is a number: `RF_MAX_FPS=30`.
  - A list has commas (or spaces) between its words: `RF_INSPECT=window,tcp`.
  - A choice is one word of a set: `RF_RENDERER=cpu`.
- **A wrong value is reported.** A value that does not fit gives one line on stderr. The line names the variable, the value and what is allowed. The variable then counts as not set.
- **`AppOptions::default()` reads nothing.** In Rust, `rf_app::AppOptions::default()` is the same in every environment. `AppOptions::from_env()` reads `RF_RENDER_THREAD` and `RF_PRESENT_MODE`. `AppWindow::open` uses `from_env`, so the variables work in an app that sets no options.
- **Many variables are read once**, at the first use. Set them before the app starts (or call `rf_util::env::set` first thing in `main`).
- **The prefix `RF_` belongs to the library.** The example apps use their own prefix for their own settings: `VTERM_FONT`, `SHOWCASE_DEMO`, `NODEGRAPH_NODES`, `MODELER_LAYOUT`.

```rust
// from: crates/renderfi/examples/guide_trouble.rs#env-api
    // the API twin of a variable with no setting of its own
    rf_util::env::set("RF_MAX_FPS", Some("30"));
    assert_eq!(rf_util::env::number::<u32>("RF_MAX_FPS"), Some(30));
    rf_util::env::set("RF_MAX_FPS", None);

    // an app reads its own variables with the same parser
    let verbose: bool = rf_util::env::on("MYAPP_VERBOSE");
    let size: Option<f32> = rf_util::env::number("MYAPP_FONT_SIZE");
```

## The variables

<!-- the tables below are made from rf_util::env::VARS; RF_GUIDE_SYNC=1 cargo test -p rf-util writes them new -->

<!-- end of the tables -->

## Variables of the scripts

The shell scripts in `scripts/` read a few variables of their own. They are not read by the library:

| Variable | Read by | What it does |
|---|---|---|
| `RF_TOOLCHAIN_BIN` | `check-apple.sh`, `check_windows.sh`, `web_env.sh` | The `bin` folder of the Rust toolchain that has the targets of the other systems. |
| `RF_WINDOWS_TARGET` | `check_windows.sh` | The Windows target to check. |
| `RF_WEB_NAME`, `RF_WEB_PROFILE` | `build_web.sh` | The folder name and the Cargo profile of a web build. |
| `RF_NATIVE_CARGO` | `test_web.sh` | The cargo that builds the native tools of the web tests. |
| `RF_AS_WORK` | the AngelScript example host | The work folder of its test run. |
