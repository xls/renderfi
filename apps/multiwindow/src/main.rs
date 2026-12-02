//! Several windows in one app (see lib.rs): a canvas, a tool palette and a
//! right-click popup menu, each with its own `Ui`, sharing one GPU device.
//!
//!   cargo run --release -p multiwindow
//!
//! Click a swatch in the tools window to set the brush, click the canvas
//! for a card; drag a swatch onto the canvas (an OS drag), or drop files
//! or text from other apps; right-click the canvas for the menu. Closing
//! the canvas quits. `RF_AUTOCLOSE_MS` closes the app after that time (for
//! checks); then it also moves some data by itself at the start.

use rf_platform as pf;
use std::time::Duration;
use renderfi::time::Instant;

/// On iOS UIKit starts first and then runs the app's code
/// (`rf_platform::launch`); elsewhere this just calls it.
fn main() {
    pf::launch(app_main);
}

fn app_main() {
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let mut app = match multiwindow::App::open(&mut platform) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("cannot open the windows: {e}");
            std::process::exit(1);
        }
    };
    println!("window system: {:?}, renderer: {}", platform.backend(), app.main.renderer.name());
    let auto_close = rf_app::auto_close();
    if auto_close.is_some() {
        // a check without a person: move data from the tools to the canvas
        app.pick(3);
        let (name, color) = multiwindow::COLORS[3];
        app.add_card(name, color);
    }
    let started = Instant::now();
    loop {
        let timeout = [app.timeout(), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            if !app.event(&mut platform, event) {
                return;
            }
        }
        // what a screen reader asked of any window (Orca: one app, a frame per window)
        if !app.screen_reader(&mut platform) {
            return;
        }
        if auto_close.is_some_and(|d| started.elapsed() >= d) {
            println!("{} card(s); tools window open: {}, menu open: {}", app.cards.len(), app.tools.is_some(), app.menu.is_some());
            return;
        }
        app.draw();
        if auto_close.is_some() && app.menu.is_none() && started.elapsed() < Duration::from_millis(100) {
            // and show the menu popup once the canvas is on screen (without
            // a grab: there was no click)
            app.open_menu(&mut platform, 300.0, 200.0, false);
        }
    }
}
