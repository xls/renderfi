//! A node editor in a window. The graph is one native widget
//! (`rf_widgets::nodegraph`, built on `renderfi::native`) inside normal
//! markup (examples/nodegraph/nodegraph.rfml).
//!
//!   cargo run --release -p nodegraph
//!
//! Drag nodes by their body, drag from port to port to connect, middle drag
//! to pan, wheel to zoom, Delete removes the selected node, F shows all.
//! Esc quits. `RF_RENDERER=cpu` forces the CPU renderer; `RF_NODES=2000`
//! starts with a large generated graph; `RF_AUTOCLOSE_MS` closes the window
//! after that time (for checks). The window glue (renderer, event mapping)
//! is rf-app, shared with the other apps.

#[path = "../../../examples/nodegraph/demo.rs"]
mod demo;

// The files of examples/nodegraph, embedded by build.rs (rf-bundle).
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::Ui;
use rf_app::{Renderer, cursor_icon, map_event};
use rf_platform as pf;
use rf_widgets::nodegraph::NodeGraph;
use std::time::{Duration, Instant};

fn main() {
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let desc = pf::WindowDesc { title: "renderfi Node Graph".into(), width: 1100, height: 700, app_id: "renderfi.nodegraph".into(), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("create window");
    // declared after the window, so it is dropped (and its surface freed) first
    let mut renderer = Renderer::new(&window);
    println!("window system: {:?}, renderer: {}", platform.backend(), renderer.name());
    // screen readers (Orca): off until one runs
    let mut access = rf_app::accessibility(&platform, &desc.title);

    let mut ui = Ui::new();
    // examples/nodegraph is in the binary (build.rs); RF_ASSETS_DIR reads it from disk
    rf_app::use_assets(&mut ui, &platform, renderfi::BundleAssets::new(ASSETS));
    let graph = demo::load(&mut ui);
    if let Some(n) = std::env::var("RF_NODES").ok().and_then(|v| v.parse().ok()) {
        rf_widgets::nodegraph::set_graph(&mut ui, graph, rf_widgets::nodegraph::sample(n));
    }

    let mut force = true;
    let mut last_cursor = pf::CursorIcon::Default;
    let auto_close = rf_app::auto_close();
    let started = Instant::now();
    let mut frames = 0u32;
    // frames follow the display (no timer while something animates)
    let mut clock = rf_app::FrameClock::new();

    'run: loop {
        // sleep until an event; the display's frame events wake the loop
        // while something animates
        let timeout = [clock.timeout(), auto_close.map(|_| Duration::from_millis(50))].into_iter().flatten().min();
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
            // Escape quits, unless the widget needs it to cancel a drag
            let escape = matches!(&input, renderfi::Input::Key { key: renderfi::Key::Escape, pressed: true, .. });
            if escape && ui.with_native::<NodeGraph, _>(graph, |g, _| g.is_dragging()) != Some(true) {
                break 'run;
            }
            let mut actions = ui.input(input);
            // handling an action can make more (a button that changes the view)
            while !actions.is_empty() {
                for a in &actions {
                    demo::handle(&mut ui, graph, a);
                }
                actions = ui.take_actions();
            }
        }
        // what a screen reader asked for (a graph's parts act through the widget)
        let mut actions = access.actions(&mut ui);
        while !actions.is_empty() {
            for a in &actions {
                demo::handle(&mut ui, graph, a);
            }
            actions = ui.take_actions();
        }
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
        let drew = ui.needs_render(pw as f32 / scale, ph as f32 / scale) || force;
        rf_app::update_access(&mut access, &window, &ui, drew);
        if !drew {
            clock.end(&mut window, &mut renderer, &ui, false);
            continue;
        }
        force = false;
        let t = Instant::now();
        if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
            eprintln!("render failed: {e}");
        }
        clock.end(&mut window, &mut renderer, &ui, true);
        force |= renderer.take_skipped();
        frames += 1;
        if std::env::var("RF_VERBOSE").is_ok() {
            let (st, n) = (ui.stats(), ui.native_stats(graph).unwrap_or_default());
            println!("frame {pw}x{ph} @{scale}: {} widget commands, {} paints, display list {} us, frame total {} us", n.commands, n.paints, st.display_list_micros, t.elapsed().as_micros());
        }
        // text goes to the widget that has the focus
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
    println!("{frames} frames drawn");
}
