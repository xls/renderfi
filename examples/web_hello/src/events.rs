//! A probe for the window backend: it writes every event it gets as a line
//! (the browser's console on the web, stdout natively) and answers a few
//! keys with calls on the window. The web test `web/tests/events.mjs`
//! sends it what a page would send and reads the lines, so the path from a
//! DOM event to an `rf_platform::Event` is tested without a browser.
//!
//!   RF_WEB_NAME=web-events scripts/build_web.sh web-hello web-events
//!   cargo run -p web-hello --bin web-events      # the same in a native window
//!
//! Keys (with Ctrl): C copies a text, V asks for the clipboard. Without:
//! T sets the title, P the pointer cursor, I turns text input on at a
//! place, L asks for the pointer lock, F for full screen. Escape ends it.
//! A drag over the window is accepted in its first format.

use rf_app::Flow;
use rf_platform as pf;

struct Probe {
    window: Option<pf::Window>,
}

fn line(text: &str) {
    #[cfg(target_arch = "wasm32")]
    pf::web::log(0, text);
    #[cfg(not(target_arch = "wasm32"))]
    println!("{text}");
}

impl rf_app::App for Probe {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "events".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        self.window = Some(platform.create_window(&desc)?);
        line(&format!("backend {:?} appearance {:?}", platform.backend(), platform.appearance()));
        Ok(())
    }

    fn event(&mut self, platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Exit };
        line(&format!("{event:?}"));
        match &event {
            pf::Event::Key { key, pressed: true, mods, .. } => match (key, mods.ctrl) {
                (pf::Key::Char('c'), true) => window.set_clipboard("from the app"),
                (pf::Key::Char('v'), true) => window.request_clipboard(),
                (pf::Key::Char('t'), false) => window.set_title("a new title"),
                (pf::Key::Char('p'), false) => window.set_cursor(pf::CursorIcon::Pointer),
                (pf::Key::Char('i'), false) => {
                    window.set_ime_allowed(true);
                    window.set_ime_cursor_area(10.0, 20.0, 2.0, 16.0);
                }
                (pf::Key::Char('l'), false) => _ = window.set_pointer_lock(true),
                (pf::Key::Char('f'), false) => window.set_fullscreen(true),
                (pf::Key::Escape, _) => return Flow::Exit,
                _ => {}
            },
            pf::Event::DragEnter { mimes, .. } => window.accept_drop(mimes.first().map(String::as_str), pf::DragAction::Copy),
            // the look of the system changed: say what it is now
            pf::Event::RedrawRequested { .. } => line(&format!("appearance {:?} size {:?}", platform.appearance(), window.size())),
            _ => {}
        }
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        Flow::Continue
    }

    fn exit(&mut self, _platform: &mut pf::Platform) {
        line("exit");
    }
}

fn main() {
    if let Err(e) = rf_app::run(Probe { window: None }) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
