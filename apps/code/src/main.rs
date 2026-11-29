//! A small code editor in a window: a file tree, tabs with one
//! `code-editor` each, a find bar and a status bar
//! (examples/code/code.rfml, logic in examples/code/demo.rs).
//!
//!   cargo run --release -p code              the sample project
//!   cargo run --release -p code -- FOLDER    a folder, with language servers
//!
//! The sample project is in the binary (build.rs). With a folder, the
//! files come from disk and language servers (rust-analyzer, clangd,
//! pyright, ...: the ones found on PATH; see `rf_lsp::Config`) give
//! diagnostics, completion, hover, go to definition, rename and format.
//! Files load in the background through the asset source. Try Ctrl+D,
//! Ctrl+click, Alt+drag, Ctrl+/, Alt+Up/Down, Ctrl+F, F12 and Ctrl+Space.
//! `RF_RENDERER=cpu` forces the CPU renderer; `RF_AUTOCLOSE_MS` closes the
//! window after that time (for checks).

// The loop is in lib.rs (`code::App`), so the tests run the same app on
// the headless platform.

fn main() {
    let folder = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    if let Err(e) = rf_app::run(code::App::new(folder)) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
