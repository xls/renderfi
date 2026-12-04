//! The showcase in a window: every CSS animation, transition and effect
//! of renderfi, with its CSS and markup in editors that apply as you type.
//!
//!   cargo run --release -p showcase
//!
//! Pick a demo at the left. In a window narrower than 720 px (a phone, a
//! narrow desktop window, a phone's browser) the list is a drawer that the
//! menu button opens, and the Code button shows the code as a sheet. The bar above the stage replays it, resets
//! the edits, slows or speeds the clock, multiplies the demo (stress) and
//! turns reduced motion on. The skin and its dark or light side are at the
//! top right. Ctrl+Shift+P shows the profiler, and in debug mode
//! (`RF_MODE=debug`) Ctrl+Shift+C picks an element for the inspector.
//! `RF_SHOW_FPS=1` adds the frame rate overlay of rf-app, `SHOWCASE_DEMO=keyframes/spinner`
//! opens a demo at the start, `RF_SKIN` (`default`, `harbor`, `mono`, `slate`, `tokyo`,
//! `platform`) and `RF_COLOR_SCHEME` choose the look,
//! `RF_SYSTEM_FONTS=0` keeps the installed fonts off (the emoji demo needs
//! them), `RF_RENDERER=cpu` forces the CPU renderer and `RF_AUTOCLOSE_MS`
//! closes the window after that time (for checks).
//!
//! The same program runs in a browser (`scripts/build_web.sh showcase`,
//! docs/platforms/web.md): the loop is `rf_app::run`, which the page drives
//! there. A browser has no environment variables, so the defaults apply;
//! the address picks the first demo instead (`index.html?demo=text/math`).

fn main() {
    if let Err(e) = rf_app::run(showcase::app::App::new()) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
