//! The REST client in a window, against a local server it starts itself on
//! 127.0.0.1 (no other host is contacted).
//!
//!   cargo run --release -p net-demo
//!
//! Click an item to see it, fill in the form and press Post, and watch the
//! live feed of the WebSocket. Set `RF_AUTOCLOSE_MS` to close it by itself.

use net_demo::{App, server::Server};
use rf_platform as pf;

/// On iOS UIKit starts first and then runs the app's code
/// (`rf_platform::launch`); elsewhere this just calls it.
fn main() {
    pf::launch(app_main);
}

fn app_main() {
    let server = Server::start();
    println!("local server on {}", server.url("/"));
    match rf_net::system_name() {
        Ok(stack) => println!("network stack: {stack}"),
        Err(e) => println!("no network stack: {e} (the requests will fail and say why)"),
    }
    let mut platform = pf::Platform::new().unwrap_or_else(|e| {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1)
    });
    let mut app = App::open(&mut platform, &server.url("/"), &server.ws_url("/ws/feed")).unwrap_or_else(|e| {
        eprintln!("cannot open the window: {e}");
        std::process::exit(1)
    });
    let close_at = rf_app::auto_close().map(|d| renderfi::time::Instant::now() + d);
    loop {
        // with an auto close, wake up now and then to look at the clock
        let wait = app.timeout().or(close_at.map(|_| std::time::Duration::from_millis(100)));
        for event in platform.wait_events(wait) {
            if !app.event(event) {
                return;
            }
        }
        app.frame();
        if close_at.is_some_and(|t| renderfi::time::Instant::now() >= t) {
            return;
        }
    }
}
