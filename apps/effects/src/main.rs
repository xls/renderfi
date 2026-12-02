//! The effects gallery in a window (examples/effects/effects.rfml, logic in
//! examples/effects/demo.rs).
//!
//!   cargo run --release -p effects
//!
//! What to look for:
//! - the glass panel blurs the picture behind it, and its shadow does not
//!   darken the panel itself;
//! - the two discs fade as one picture, and the four squares mix with the
//!   picture behind them (multiply, screen, overlay, difference);
//! - the two masks fade a bar out to the right and cut a soft round spot;
//! - a click on the card turns it over in 3D;
//! - the carousel shows its neighbours turned at the sides: swipe it or use
//!   the arrow keys;
//! - a click on "Go" morphs the square into a pill: the size, the corners,
//!   the gradient, the shadows, the outline and the weight of the text all
//!   change together, and the pill blurs the stripes behind it;
//! - the last row shows gradients, a border per side, corners, a focus
//!   ring, inset shadows and a text shadow.
//!
//! Esc quits. `RF_RENDERER=cpu` forces the CPU renderer; `RF_AUTOCLOSE_MS`
//! closes the window after that time (for checks); `RF_ASSETS_DIR` reads
//! effects.rfml from disk, so edits show after a restart.

#[path = "../../../examples/effects/demo.rs"]
mod demo;

// The files of examples/effects, embedded by build.rs (rf-bundle).
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::Ui;
use rf_app::{Renderer, cursor_icon, map_event};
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
    let (width, height) = demo::SIZE;
    let desc = pf::WindowDesc { title: "renderfi Effects".into(), width: width as u32, height: height as u32, app_id: "renderfi.effects".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("create window");
    // declared after the window, so it is dropped (and its surface freed) first
    let mut renderer = Renderer::new(&window);
    println!("window system: {:?}, renderer: {}", platform.backend(), renderer.name());

    let mut ui = Ui::new();
    // examples/effects is in the binary (build.rs); RF_ASSETS_DIR reads it from disk
    rf_app::use_assets(&mut ui, &platform, renderfi::BundleAssets::new(ASSETS));
    let mut gallery = demo::load(&mut ui);

    let mut force = true;
    let mut last_cursor = pf::CursorIcon::Default;
    let auto_close = rf_app::auto_close();
    let started = Instant::now();
    // with RF_AUTOCLOSE_MS the gallery shows its moving parts by itself
    let mut demo_steps = auto_close.map(|_| [(0.3, "morph"), (0.3, "card")].into_iter());
    let mut next_step = demo_steps.as_mut().and_then(Iterator::next);

    'run: loop {
        // wake up for animations; otherwise sleep until an event
        let wake = gallery.widgets.wake_at().map(|t| Duration::from_secs_f64((t - ui.now()).max(0.0)));
        let timeout = if ui.is_animating() { Some(Duration::from_millis(4)) } else { [wake, auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min() };
        for event in platform.wait_events(timeout) {
            match &event {
                pf::Event::CloseRequested { .. } => break 'run,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                _ => {}
            }
            let Some(input) = map_event(&event) else { continue };
            if matches!(&input, renderfi::Input::Key { key: renderfi::Key::Escape, pressed: true, .. }) {
                break 'run;
            }
            gallery.input(&mut ui, input);
        }
        if auto_close.is_some_and(|after| started.elapsed() >= after) {
            break;
        }
        if let Some((at, id)) = next_step
            && started.elapsed().as_secs_f64() >= at
        {
            let target = demo::node(&ui, id);
            gallery.click(&mut ui, target);
            next_step = demo_steps.as_mut().and_then(Iterator::next);
        }
        // render only when the picture would change (idle = no work)
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let changed = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        let drew = gallery.frame(&mut ui) || changed || force;
        if !drew {
            continue;
        }
        force = false;
        if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        let cursor = cursor_icon(&ui);
        if cursor != last_cursor {
            window.set_cursor(cursor);
            last_cursor = cursor;
        }
        for w in ui.take_warnings() {
            eprintln!("warning: {w}");
        }
    }
}
