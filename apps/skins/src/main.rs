//! The skin gallery in a window: every widget of rf-widgets on one page
//! (examples/skins/skins.rfml, logic in examples/skins/demo.rs).
//!
//!   cargo run --release -p skins
//!
//! Pick a skin with the control at the top right, and its dark or light
//! side with the switch next to it. `RF_SKIN=harbor|mono|slate|default|platform`
//! and `RF_SCHEME=dark|light` choose the start. `RF_SKIN_FILE=my.css` shows
//! a skin of your own from the asset folder (`RF_ASSETS_DIR`); it reloads
//! when the file changes. `RF_SYSTEM_FONTS=1` turns the installed fonts on,
//! so the font families a skin names apply. Esc quits. `RF_RENDERER=cpu`
//! forces the CPU renderer; `RF_AUTOCLOSE_MS` closes the window after that
//! time (for checks).

#[path = "../../../examples/skins/demo.rs"]
mod demo;

// The files of examples/skins, embedded by build.rs (rf-bundle).
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::Ui;
use rf_app::{Renderer, cursor_icon, map_event};
use rf_platform as pf;
use rf_widgets::skin::{self, Scheme, Skin};
use std::time::{Duration, Instant};

fn main() {
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let desc = pf::WindowDesc { title: "renderfi Skins".into(), width: 1360, height: 860, app_id: "renderfi.skins".into(), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("create window");
    // declared after the window, so it is dropped (and its surface freed) first
    let mut renderer = Renderer::new(&window);
    println!("window system: {:?}, renderer: {}", platform.backend(), renderer.name());
    // screen readers (Orca): off until one runs
    let mut access = rf_app::accessibility(&platform, &desc.title);

    let mut ui = Ui::new();
    // examples/skins is in the binary (build.rs); RF_ASSETS_DIR reads it from disk
    rf_app::use_assets(&mut ui, &platform, renderfi::BundleAssets::new(ASSETS));
    if std::env::var_os("RF_SYSTEM_FONTS").is_some() {
        ui.enable_system_fonts();
    }
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    let skin = match env("RF_SKIN").as_str() {
        "platform" => Skin::platform(),
        name => Skin::ALL.into_iter().find(|s| s.name() == name).unwrap_or_default(),
    };
    let scheme = if env("RF_SCHEME") == "light" { Scheme::Light } else { Scheme::Dark };
    let mut gallery = demo::load(&mut ui, skin, scheme);
    if let Ok(path) = std::env::var("RF_SKIN_FILE")
        && let Err(e) = skin::set_file(&mut ui, &path)
    {
        eprintln!("skin file: {e}");
    }

    // frames follow the display (no timer while something animates)
    let mut clock = rf_app::FrameClock::new();
    let mut force = true;
    let mut last_cursor = pf::CursorIcon::Default;
    let auto_close = rf_app::auto_close();
    let started = Instant::now();

    'run: loop {
        // wake up for waiting tooltips; otherwise sleep until an event
        // (animations: the display's frame events wake the loop)
        let tooltip = gallery.widgets.wake_at().map(|t| Duration::from_secs_f64((t - ui.now()).max(0.0)));
        let timeout = [clock.timeout(), tooltip, auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            if clock.event(window.id(), &event) {
                continue;
            }
            match &event {
                pf::Event::CloseRequested { .. } => break 'run,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                pf::Event::Focused { focused, .. } => access.set_window(&desc.title, *focused),
                _ => {}
            }
            let Some(input) = map_event(&event) else { continue };
            // Escape quits, unless a popup, a dialog or a field needs it
            let escape = matches!(&input, renderfi::Input::Key { key: renderfi::Key::Escape, pressed: true, .. });
            if escape && !gallery.widgets.popup_open() && gallery.widgets.open_dialogs().is_empty() && ui.editing().is_none() {
                break 'run;
            }
            gallery.input(&mut ui, input);
        }
        // what a screen reader asked for
        let actions = access.actions(&mut ui);
        gallery.actions(&mut ui, actions);
        if auto_close.is_some_and(|after| started.elapsed() >= after) {
            break;
        }
        // may the window draw now? (else the display's next frame event
        // wakes the loop)
        if !clock.begin(&mut window, &mut renderer, &mut ui) {
            continue;
        }
        // render only when the picture would change (idle = no work)
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let changed = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        // after the update: popups, tooltips and new widgets find their place
        let drew = gallery.frame(&mut ui) || changed || force;
        rf_app::update_access(&mut access, &window, &ui, drew);
        if !drew {
            clock.end(&mut window, &mut renderer, &ui, false);
            continue;
        }
        force = false;
        if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        clock.end(&mut window, &mut renderer, &ui, true);
        force |= renderer.take_skipped();
        window.set_ime_allowed(ui.editing().is_some() || ui.native_focused());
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
