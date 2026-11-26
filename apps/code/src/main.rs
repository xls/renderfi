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

#[path = "../../../examples/code/demo.rs"]
mod demo;

// The files of examples/code, embedded by build.rs (rf-bundle).
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::Ui;
use rf_app::AppWindow;
use rf_platform as pf;
use std::time::Instant;

fn main() {
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let mut ui = Ui::new();
    rf_app::use_assets(&mut ui, &platform, renderfi::BundleAssets::new(ASSETS));
    let mut app = match std::env::args_os().nth(1).map(std::path::PathBuf::from) {
        Some(folder) => {
            let (config, problems) = rf_lsp::Config::load("renderfi-code", Some(&folder));
            for p in problems {
                eprintln!("{p}");
            }
            let mut app = demo::load_folder(&mut ui, &folder, config);
            let waker = platform.waker();
            app.set_wake_callback(std::sync::Arc::new(move || waker.wake()));
            app
        }
        None => {
            let mut app = demo::load(&mut ui);
            app.open(&mut ui, &format!("{}/src/main.rs", demo::PROJECT));
            app
        }
    };
    let desc = pf::WindowDesc { title: "renderfi code".into(), width: 1200, height: 760, app_id: "renderfi.code".into(), ..Default::default() };
    let mut win = AppWindow::open(&mut platform, &desc, ui, None).expect("create window");
    println!("window system: {:?}, renderer: {}", platform.backend(), win.renderer.name());
    let mut access = rf_app::accessibility(&platform, &desc.title);
    let auto_close = rf_app::auto_close();
    let started = Instant::now();

    'run: loop {
        let wait = [win.timeout(), app.timeout(), auto_close.map(|_| std::time::Duration::from_millis(50))].into_iter().flatten().min();
        for event in platform.wait_events(wait) {
            if let pf::Event::CloseRequested { .. } = event {
                break 'run;
            }
            let mut actions = win.event(&event);
            actions.extend(win.access_actions(&mut access));
            // handling an action can make more (a tab that opens a file)
            while !actions.is_empty() {
                for a in &actions {
                    for effect in app.handle(&mut win.ui, a) {
                        match effect {
                            demo::Effect::Copy(text) => win.window.set_clipboard(&text),
                            // the text comes back as Event::Clipboard; AppWindow
                            // gives it to the focused editor
                            demo::Effect::Paste => win.window.request_clipboard(),
                        }
                    }
                }
                actions = win.ui.take_actions();
            }
        }
        if auto_close.is_some_and(|after| started.elapsed() >= after) {
            break;
        }
        let drew = win.draw();
        // files that arrived go into their editors, and the language
        // servers' answers into theirs (the next draw shows them)
        app.after_update(&mut win.ui);
        // what that did (a tab to open, a server's edits)
        let mut actions = win.ui.take_actions();
        while !actions.is_empty() {
            for a in &actions {
                app.handle(&mut win.ui, a);
            }
            actions = win.ui.take_actions();
        }
        win.update_access(&mut access, drew);
    }
}
